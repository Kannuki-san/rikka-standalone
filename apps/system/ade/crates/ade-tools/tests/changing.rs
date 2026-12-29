use std::path::PathBuf;

use ade_tools::{BASH, ChangeSet, CommandEffect, WRITE};
use rikka_agent::Reply;
use rikka_llm::json;

use crate::support::Project;

fn effect(reply: Reply) -> CommandEffect {
    let detail = reply
        .into_parts()
        .detail
        .expect("the person is told the effect");
    serde_json::from_value(detail).expect("a command tells its effect")
}

fn with_gate() -> (Project, PathBuf) {
    let project = Project::open();
    project.holds(".gitignore", "ignored/\n");
    project.holds("ignored/kept", "");
    let go = project.at("ignored/go");
    let made = std::process::Command::new("mkfifo")
        .arg(&go)
        .status()
        .expect("failed to run mkfifo");
    assert!(made.success());
    (project, go)
}

fn paths(changes: &ChangeSet) -> Vec<&str> {
    changes
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect()
}

#[tokio::test]
async fn command_tells_the_person_what_it_changed_but_not_the_model() {
    let project = Project::open();
    project.holds("a.txt", "one\n");

    let reply = project
        .call(
            BASH,
            json!({ "command": "sed -i s/one/two/ a.txt; echo new > b.txt; exit 3" }),
        )
        .await
        .expect("call input should parse");

    assert!(reply.is_failed());
    assert!(!reply.text().contains("b.txt"), "{}", reply.text());
    let changes = effect(reply).changes;
    assert_eq!(paths(&changes), ["a.txt", "b.txt"]);
    assert_eq!((changes.added(), changes.removed()), (2, 1));

    let looked = project
        .call(BASH, json!({ "command": "cat a.txt" }))
        .await
        .expect("call input should parse");
    assert!(looked.into_parts().detail.is_none());
}

#[tokio::test]
async fn changes_of_a_job_arrive_when_it_ends() {
    let (project, go) = with_gate();

    let command = "echo early > early.txt; cat ignored/go; echo late > late.txt";
    let reply = project
        .call(BASH, json!({ "command": command, "timeout": 2000 }))
        .await
        .expect("call input should parse");
    let effect = effect(reply);
    assert_eq!(paths(&effect.changes), ["early.txt"]);
    let awaited = effect.awaited.expect("the command still runs");

    project
        .call(WRITE, json!({ "path": "own.txt", "content": "own\n" }))
        .await
        .expect("call input should parse");
    std::fs::write(&go, "").expect("the command reads on");
    project.toolbox().jobs().notices().wait().await;

    let mut arrived = project.toolbox().jobs().take_changes();
    assert_eq!(arrived.len(), 1);
    let (command, changes) = arrived.remove(0);
    assert_eq!(command, awaited);
    assert_eq!(paths(&changes), ["early.txt", "late.txt"]);
    assert!(!project.toolbox().jobs().holds_changes());
}

#[tokio::test]
async fn a_job_that_undoes_its_changes_says_so() {
    let (project, go) = with_gate();

    let command = "echo part > part.txt; cat ignored/go; rm part.txt";
    let reply = project
        .call(BASH, json!({ "command": command, "timeout": 2000 }))
        .await
        .expect("call input should parse");
    assert_eq!(paths(&effect(reply).changes), ["part.txt"]);

    std::fs::write(&go, "").expect("the command reads on");
    project.toolbox().jobs().notices().wait().await;

    let arrived = project.toolbox().jobs().take_changes();
    assert_eq!(arrived.len(), 1);
    assert!(arrived[0].1.is_empty());
}
