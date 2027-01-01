use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ade_thread::{Assistant, Desk, Thread};
use ade_tools::{Entry, Machine, Toolbox, facts};
use futures_util::StreamExt;
use rikka_agent::{CompactionPrompts, Function};
use rikka_llm::{Tool, json};
use rikka_prompt::{Facts, Prompt};
use rikka_sync::Mutex;
use rikka_test_llm::Scripted;
use tokio::sync::{Barrier, mpsc};

use crate::support::connected_model;

const AGENT: &str = r#"+++
name = "Agent"

[limits]
most = 8

[params]
tasks = "The agents to start."
task = "What the agent is to do."
label = "A short name for the agent."
job = "The agent job to carry on with."
model = "The model to run it on."
effort = "How hard it is to think."
+++

Starts agents.
"#;

const SCREEN: &str = "Screen";
const AT_WORK: usize = 3;

struct Studio {
    screens: AtomicUsize,
    meeting: Barrier,
    used: Mutex<Vec<usize>>,
    closed: mpsc::UnboundedSender<usize>,
}

struct Screen {
    number: usize,
    studio: Arc<Studio>,
}

impl Screen {
    fn new(studio: Arc<Studio>) -> Screen {
        Screen {
            number: studio.screens.fetch_add(1, Ordering::Relaxed) + 1,
            studio,
        }
    }
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Screen {}", self.number)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.studio.closed.send(self.number);
    }
}

impl Machine for Screen {
    fn tool(&self, _prompt: &Prompt, _facts: &Facts) -> ade_tools::Result<Option<Function>> {
        let tool = Tool::new(SCREEN)
            .description("Works the screen.")
            .build()
            .expect("the tool should be declared");
        let (number, studio) = (self.number, Arc::clone(&self.studio));
        Ok(Some(Function::new(tool, move |_| {
            let studio = Arc::clone(&studio);
            async move {
                studio.used.lock().push(number);
                studio.meeting.wait().await;
                Ok::<_, String>(format!("on screen {number}"))
            }
        })))
    }

    fn isolated(&self) -> Arc<dyn Machine> {
        Arc::new(Screen::new(Arc::clone(&self.studio)))
    }

    fn enter(&self) -> Option<Box<dyn Entry>> {
        None
    }
}

async fn asked(desk: &mut Desk, scripted: &Scripted) {
    let mut replies = desk
        .ask(connected_model(scripted), "go on")
        .expect("agent should build");
    while let Some(reply) = replies.next().await {
        desk.apply(&reply);
    }
}

fn all_work_a_screen(scripted: &Scripted, tasks: rikka_llm::Value) {
    scripted.asks("Agent", json!({ "tasks": tasks }));
    for _ in 0..AT_WORK {
        scripted.asks(SCREEN, json!({}));
    }
    for _ in 0..AT_WORK * 2 {
        scripted.says("Done.");
    }
}

#[tokio::test]
async fn every_run_of_an_agent_has_a_machine_of_its_own() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let (closed, mut closing) = mpsc::unbounded_channel();
    let studio = Arc::new(Studio {
        screens: AtomicUsize::new(0),
        meeting: Barrier::new(AT_WORK),
        used: Mutex::default(),
        closed,
    });
    let toolbox = Toolbox::builder(folder.path())
        .machine(Screen::new(Arc::clone(&studio)))
        .build()
        .expect("tools should be declared");
    let assistant = Assistant::builder(toolbox)
        .compaction_prompts(CompactionPrompts::new("Say what has happened so far."))
        .subagents(
            Vec::new(),
            &Prompt::read("agent", AGENT).expect("document should parse"),
            &facts().expect("shipped documents should parse"),
        )
        .build()
        .expect("prompts and tools should load");
    let mut desk = Desk::new(Thread::new());
    let _unequipped = desk.equip(assistant);

    let scripted = Scripted::new();
    for (tasks, screens) in [
        (
            json!([{ "label": "one", "task": "Look." }, { "label": "two", "task": "Look." }]),
            [2, 3],
        ),
        (
            json!([{ "job": 1, "task": "Look again." }, { "job": 2, "task": "Look again." }]),
            [4, 5],
        ),
    ] {
        all_work_a_screen(&scripted, tasks);
        asked(&mut desk, &scripted).await;

        let mut used = std::mem::take(&mut *studio.used.lock());
        used.sort_unstable();
        assert_eq!(used, [1, screens[0], screens[1]]);

        let mut gone = [
            closing.recv().await.expect("an agent's screen closes"),
            closing.recv().await.expect("the other's closes too"),
        ];
        gone.sort_unstable();
        assert_eq!(gone, screens);
        let agents = desk
            .assistant()
            .and_then(Assistant::subagents)
            .expect("the assistant has agents");
        assert!(agents.machine(1).is_none() && agents.machine(2).is_none());

        while scripted.remaining() > 0 {
            asked(&mut desk, &scripted).await;
        }
    }
    assert!(
        closing.try_recv().is_err(),
        "the conversation keeps its own"
    );
}
