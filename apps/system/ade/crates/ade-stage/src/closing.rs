use ade_browser::KIT as BROWSER;
use ade_tools::{Error, Machine as _, Result};
use rikka_prompt::{Facts, Prompt};
use rikka_tool::{Function, Reply, Schema, Tool, Value};
use serde::Deserialize;

use crate::stage::Stage;

#[derive(Debug, Deserialize)]
struct Args {
    apps: Vec<String>,
    #[serde(default)]
    discard: bool,
}

pub(crate) fn declare(stage: &Stage, prompt: &Prompt, facts: &Facts) -> Result<Function> {
    let tool = Tool::new(prompt.name())
        .description(prompt.body(facts)?)
        .param(
            "apps",
            Schema::array(Schema::string()).describe(prompt.param("apps", facts)?),
        )
        .boolean("discard", prompt.param("discard", facts)?)
        .optional("discard")
        .build()
        .map_err(|error| Error::Undeclarable {
            name: prompt.name().to_owned(),
            reason: error.to_string(),
        })?;
    let stage = stage.clone();
    Ok(Function::new(tool, move |input: Value| {
        let stage = stage.clone();
        async move { close(&stage, input).await }
    }))
}

async fn close(stage: &Stage, input: Value) -> std::result::Result<Reply, String> {
    let Args { apps, discard } =
        serde_json::from_value(input).map_err(|error| format!("invalid arguments: {error}"))?;
    if apps.is_empty() {
        return Err("no apps given".to_owned());
    }
    let mut lines = Vec::new();
    let mut failed = false;
    for app in apps {
        lines.push(match put_away(stage, &app, discard).await {
            Ok(true) => format!("{app} closed"),
            Ok(false) => format!("{app} was not open"),
            Err(reason) => {
                failed = true;
                format!("{app} {reason}")
            }
        });
    }
    let reply = Reply::new(lines.join("\n"));
    Ok(match failed {
        true => reply.failed(),
        false => reply,
    })
}

async fn put_away(stage: &Stage, app: &str, discard: bool) -> std::result::Result<bool, String> {
    match stage.browser() {
        Some(browser) if app.eq_ignore_ascii_case(BROWSER.name()) => Ok(browser.put_away()),
        _ => {
            let closed = stage.apps().put_away(app, discard).await?;
            if !closed {
                known(stage, app)?;
            }
            Ok(closed)
        }
    }
}

fn known(stage: &Stage, app: &str) -> std::result::Result<(), String> {
    let sets = stage.toolkit_sets();
    let kits: Vec<_> = sets.iter().flat_map(|set| set.kits().to_vec()).collect();
    let names: Vec<&str> = kits.iter().map(|kit| kit.name()).collect();
    match names.iter().any(|name| name.eq_ignore_ascii_case(app)) {
        true => Ok(()),
        false => Err(format!(
            "is not among the apps you can open: {}",
            names.join(", ")
        )),
    }
}
