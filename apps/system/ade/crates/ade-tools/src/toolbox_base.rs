use std::path::PathBuf;
use std::sync::Arc;

use ade_web::Web;
use rikka_agent::{Deferred, Function, Reply, ToolKitRegistry, ToolKitSet};
use rikka_file_edit::Files;
use rikka_llm::{Tool, Value};
use rikka_prompt::Facts;
use rikka_sync::Mutex;

use crate::askpass::Askpass;
use crate::docs::{
    ASK, BASH, CLOSE_APP, COMPUTER, DEFERRED, Docs, EDIT, IMAGE_SEARCH, JOB, SANDBOX, SECRET,
    TOOL_SEARCH, TOOL_SEARCH_SERVERS, VIEW, WEB_FETCH, WEB_SEARCH, WRITE,
};
use crate::error::{Error, Result};
use crate::file_access::FileAccess;
use crate::file_history::FileHistory;
use crate::jobs::Jobs;
use crate::limits::most;
use crate::logs::Logs;
use crate::machine::Machine;
use crate::path_instructions::PathInstructions;
use crate::questions::Questions;
use crate::sandbox::Sandbox;
use crate::secrets::Secrets;
use crate::toolbox_builder::ToolboxBuilder;
use crate::view::Sight;
use crate::{
    ask, bash, edit, image_search, job, request_secret, tool_search, view, web_fetch, web_search,
    write,
};

#[derive(Debug)]
pub(crate) struct ToolboxBase {
    docs: Docs,
    facts: Facts,
    web: Option<Web>,
    aside: Arc<dyn PathInstructions>,
    tools: Vec<Function>,
    deferred: Vec<Function>,
    toolkit_sets: Vec<ToolKitSet>,
    files: Arc<Files>,
    logs: Logs,
    retained: usize,
    askpass: Option<PathBuf>,
    sandbox: Option<Sandbox>,
}

pub(crate) struct Owned {
    pub(crate) questions: Option<Questions>,
    pub(crate) machine: Option<Arc<dyn Machine>>,
    pub(crate) secrets: Secrets,
    pub(crate) askpass: Option<Askpass>,
    pub(crate) history: FileHistory,
    pub(crate) connected: Option<ToolKitSet>,
    pub(crate) jobs: Jobs,
}

impl Owned {
    pub(crate) fn asking(
        base: &ToolboxBase,
        machine: Option<Arc<dyn Machine>>,
        connected: Option<ToolKitSet>,
    ) -> Owned {
        let questions = Questions::new();
        Owned {
            askpass: base
                .askpass
                .as_deref()
                .and_then(|helper| Askpass::new(helper, questions.clone())),
            questions: Some(questions),
            machine,
            secrets: Secrets::new(),
            history: FileHistory::default(),
            connected,
            jobs: base.jobs(),
        }
    }
}

pub(crate) struct ToolboxParts {
    pub(crate) functions: Vec<Function>,
    pub(crate) deferred: Deferred,
    pub(crate) searchable: Option<String>,
    pub(crate) toolkits: Option<ToolKitRegistry>,
    pub(crate) machine: Option<Arc<dyn Machine>>,
    pub(crate) questions: Option<Questions>,
}

impl ToolboxBase {
    pub(crate) fn new(builder: &ToolboxBuilder) -> Result<ToolboxBase> {
        let files = Files::open(&builder.root)
            .map_err(|error| Error::Rootless {
                path: builder.root.display().to_string(),
                reason: error.to_string(),
            })?
            .with_granted(builder.granted.iter().cloned());

        let docs = Docs::load()?;
        let facts = docs.facts();
        let logs = Logs::new(files.root(), most(docs.get(BASH)?, "kept_logs")?);
        let retained = most(docs.get(BASH)?, "retain_bytes")?;
        Ok(ToolboxBase {
            docs,
            facts,
            web: builder.web.clone(),
            aside: Arc::clone(&builder.aside),
            tools: builder.tools.clone(),
            deferred: builder.deferred.clone(),
            toolkit_sets: builder.toolkit_sets.clone(),
            files: Arc::new(files),
            logs,
            retained,
            askpass: builder.askpass.clone(),
            sandbox: builder.sandbox.clone(),
        })
    }

    pub(crate) fn jobs(&self) -> Jobs {
        Jobs::new(self.retained)
    }

    pub(crate) fn instantiate(&self, owned: Owned) -> Result<ToolboxParts> {
        let Owned {
            questions,
            machine,
            secrets,
            askpass,
            history,
            connected,
            jobs,
        } = owned;
        let docs = &self.docs;
        let facts = &self.facts;

        let (bash, sight) = match self.sandbox {
            Some(_) => (docs.get(SANDBOX)?, Sight::Inside),
            None => (docs.get(BASH)?, Sight::Everywhere),
        };

        let shell = bash::Bash {
            files: Arc::clone(&self.files),
            history: history.clone(),
            jobs: jobs.clone(),
            logs: self.logs.clone(),
            machine: machine.clone(),
            sandbox: self.sandbox.clone(),
            secrets: secrets.clone(),
            askpass,
            told_failure: Mutex::new(None),
        };
        let mut functions = vec![
            bash::declare(shell, bash, facts)?,
            job::declare(&jobs, docs.get(JOB)?, facts)?,
            view::declare(&self.files, sight, docs.get(VIEW)?, facts)?,
        ];
        if let Some(machine) = &machine {
            functions.extend(machine.tool(docs.get(COMPUTER)?, facts)?);
            functions.extend(machine.closing_tool(docs.get(CLOSE_APP)?, facts)?);
        }
        let access = Arc::new(FileAccess {
            files: Arc::clone(&self.files),
            history: history.clone(),
            aside: Arc::clone(&self.aside),
        });
        functions.extend([
            write::declare(&access, docs.get(WRITE)?, facts)?,
            edit::declare(&access, docs.get(EDIT)?, facts)?,
        ]);

        if let Some(web) = &self.web {
            functions.extend([
                web_search::declare(web, docs.get(WEB_SEARCH)?, facts)?,
                web_fetch::declare(web, &self.files, docs.get(WEB_FETCH)?, facts)?,
                image_search::declare(web, &self.files, docs.get(IMAGE_SEARCH)?, facts)?,
            ]);
        }

        if let Some(questions) = &questions {
            functions.push(ask::declare(questions, docs.get(ASK)?, facts)?);
            if self.sandbox.is_none() {
                functions.push(request_secret::declare(
                    questions,
                    &secrets,
                    docs.get(SECRET)?,
                    facts,
                )?);
            }
        }
        functions.extend(self.tools.iter().cloned());

        let deferred = Deferred::new();
        for name in docs.deferred() {
            deferred.defer(name);
        }

        let mut searchable: Vec<Tool> = functions
            .iter()
            .filter(|function| deferred.is_hidden(function.name()))
            .map(|function| function.tool().clone())
            .collect();

        for function in self.deferred.iter().cloned() {
            deferred.defer(function.name());
            searchable.push(function.tool().clone());
            functions.push(function);
        }

        let shared: Vec<ToolKitSet> = machine
            .iter()
            .flat_map(|machine| machine.toolkit_sets())
            .chain(self.toolkit_sets.iter().cloned())
            .collect();
        let kits = (!shared.is_empty()).then(|| ToolKitRegistry::new(shared.iter().cloned()));
        let mut listed = None;
        if !searchable.is_empty() || kits.is_some() {
            let document = match kits {
                Some(_) => TOOL_SEARCH_SERVERS,
                None => TOOL_SEARCH,
            };
            if !searchable.is_empty() {
                let mut facts = facts.clone();
                facts.set("deferred_tools", names(&searchable));
                listed = Some(docs.get(DEFERRED)?.body(&facts)?);
            }
            functions.push(tool_search::declare(
                &deferred,
                searchable,
                kits,
                docs.get(document)?,
                facts,
            )?);
        }

        let shelves: Vec<ToolKitSet> = connected.into_iter().chain(shared).collect();
        Ok(ToolboxParts {
            functions: functions
                .into_iter()
                .map(|function| masked(function, &secrets))
                .collect(),
            deferred,
            searchable: listed,
            toolkits: (!shelves.is_empty()).then(|| ToolKitRegistry::new(shelves)),
            machine,
            questions,
        })
    }
}

fn masked(function: Function, secrets: &Secrets) -> Function {
    let unmasked = function.clone();
    let secrets = secrets.clone();
    function.handled_by(move |input: Value| {
        let answer = unmasked.call(input);
        let secrets = secrets.clone();
        async move {
            let masks = secrets.masks();
            match answer.await {
                Ok(reply) => Ok::<Reply, String>(masks.mask_reply(reply)),
                Err(error) => Err(masks.mask(&error).into_owned()),
            }
        }
    })
}

fn names(searchable: &[Tool]) -> String {
    searchable
        .iter()
        .map(Tool::name)
        .collect::<Vec<&str>>()
        .join("\n")
}
