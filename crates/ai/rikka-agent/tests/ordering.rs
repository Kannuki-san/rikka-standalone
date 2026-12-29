use std::sync::{Arc, Mutex};
use std::time::Duration;

use rikka_agent::{
    Access, Agent, CancelToken, Content, Function, Message, Tool, ToolResult, ToolUse, Value, json,
};
use rikka_test_llm::Scripted;
use tokio::sync::Barrier;

type Journal = Arc<Mutex<Vec<String>>>;

fn journalled(name: &str, access: Access, journal: &Journal) -> Function {
    let tool = Tool::new(name)
        .description("Writes down when it runs")
        .build()
        .expect("tool should be valid");
    let (name, journal) = (name.to_owned(), Arc::clone(journal));
    Function::new(tool, move |input: Value| {
        let (name, journal) = (name.clone(), Arc::clone(&journal));
        async move {
            let note = |what: &str| {
                journal
                    .lock()
                    .expect("journal should be writable")
                    .push(format!("{name} {what}"));
            };
            note("starts");
            tokio::task::yield_now().await;
            note("ends");
            match input["fails"].as_bool() {
                Some(true) => Err("it failed".to_owned()),
                _ => Ok("done".to_owned()),
            }
        }
    })
    .with_access(access)
}

fn calls(asked: &[(&str, Value)]) -> Vec<ToolUse> {
    asked
        .iter()
        .enumerate()
        .map(|(index, (name, input))| ToolUse::new(format!("call_{index}"), *name, input.clone()))
        .collect()
}

fn results(message: &Message) -> Vec<ToolResult> {
    message
        .content()
        .iter()
        .filter_map(|content| match content {
            Content::ToolResult(result) => Some(result.clone()),
            _ => None,
        })
        .collect()
}

async fn answered(asked: &[(&str, Value)]) -> (Vec<String>, Vec<ToolResult>) {
    let script = Scripted::new();
    script.asks_all(calls(asked)).says("done");
    let journal = Journal::default();
    let agent = Agent::new(script.model())
        .function(journalled("edit", Access::Edits, &journal))
        .function(journalled("run", Access::Acts, &journal))
        .function(journalled("read", Access::Reads, &journal))
        .build()
        .expect("agent configuration should be valid");

    let mut chat = agent.session();
    chat.send("go").await.expect("run should finish");

    let answered = results(&chat.history()[2]);
    let ids: Vec<&str> = answered.iter().map(ToolResult::id).collect();
    let expected: Vec<String> = (0..asked.len())
        .map(|index| format!("call_{index}"))
        .collect();
    assert_eq!(ids, expected, "every call is answered, in the order asked");
    let journal = journal.lock().expect("journal should be readable").clone();
    (journal, answered)
}

#[tokio::test]
async fn calls_that_change_something_run_one_after_another() {
    let (journal, _) = answered(&[
        ("read", json!({})),
        ("edit", json!({})),
        ("run", json!({ "fails": true })),
        ("edit", json!({})),
        ("read", json!({})),
    ])
    .await;

    assert_eq!(
        journal,
        [
            "read starts",
            "read ends",
            "edit starts",
            "edit ends",
            "run starts",
            "run ends",
            "edit starts",
            "edit ends",
            "read starts",
            "read ends",
        ]
    );
}

#[tokio::test]
async fn failed_edit_holds_back_later_commands_but_not_edits_or_reads() {
    let (journal, answered) = answered(&[
        ("run", json!({})),
        ("edit", json!({ "fails": true })),
        ("edit", json!({})),
        ("run", json!({})),
        ("read", json!({})),
    ])
    .await;

    let started: Vec<&String> = journal
        .iter()
        .filter(|entry| entry.ends_with("starts"))
        .collect();
    assert_eq!(
        started,
        ["run starts", "edit starts", "edit starts", "read starts"]
    );
    let failed: Vec<bool> = answered.iter().map(ToolResult::is_failed).collect();
    assert_eq!(failed, [false, true, false, true, false]);
}

#[tokio::test]
async fn neighbouring_reads_run_side_by_side() {
    let script = Scripted::new();
    script
        .asks_all(calls(&[("meet", json!({})), ("meet", json!({}))]))
        .says("done");
    let barrier = Arc::new(Barrier::new(2));
    let tool = Tool::new("meet")
        .description("Waits for the other call")
        .build()
        .expect("tool should be valid");
    let meeting = Function::new(tool, move |_: Value| {
        let barrier = Arc::clone(&barrier);
        async move {
            barrier.wait().await;
            Ok::<_, String>("met".to_owned())
        }
    })
    .with_access(Access::Reads);
    let agent = Agent::new(script.model())
        .function(meeting)
        .build()
        .expect("agent configuration should be valid");

    tokio::time::timeout(Duration::from_secs(5), agent.run("go"))
        .await
        .expect("the reads should meet")
        .expect("run should finish");
}

#[tokio::test]
async fn stop_leaves_waiting_calls_unrun_but_answered() {
    let script = Scripted::new();
    script.asks_all(calls(&[("stop", json!({})), ("run", json!({}))]));
    let cancel = CancelToken::new();
    let stopping = cancel.clone();
    let tool = Tool::new("stop")
        .description("Stops the run")
        .build()
        .expect("tool should be valid");
    let journal = Journal::default();
    let agent = Agent::new(script.model())
        .function(Function::new(tool, move |_: Value| {
            stopping.cancel();
            async { Ok::<_, String>("stopping".to_owned()) }
        }))
        .function(journalled("run", Access::Acts, &journal))
        .cancel_token(cancel)
        .build()
        .expect("agent configuration should be valid");

    let mut chat = agent.session();
    chat.send("go").await.expect_err("the run was stopped");

    assert!(
        journal
            .lock()
            .expect("journal should be readable")
            .is_empty()
    );
    let last = chat
        .history()
        .last()
        .expect("transcript should not be empty");
    let answered = results(last);
    assert_eq!(answered.len(), 2);
    assert!(answered[1].is_failed());
}
