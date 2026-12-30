use std::io::Read;
use std::time::Duration;

use ade_tools::{BASH, JOB, end_commands};
use rikka_llm::json;

use crate::support::Project;

const PATIENCE: Duration = Duration::from_secs(10);

#[tokio::test]
async fn command_runs_in_project_and_returns_output() {
    let project = Project::open();
    project.holds("here.txt", "");

    let reply = project
        .call(BASH, json!({ "command": "ls" }))
        .await
        .expect("call input should parse");
    assert_eq!(reply.text(), "here.txt");
    assert!(!reply.is_failed());
    assert!(project.logged().is_empty(), "a short answer leaves no log");

    let failed = project
        .call(BASH, json!({ "command": "echo oh no >&2; exit 3" }))
        .await
        .expect("call input should parse");
    assert!(failed.is_failed(), "{}", failed.text());
    assert!(failed.text().contains("code 3"), "{}", failed.text());
    assert!(failed.text().contains("oh no"), "{}", failed.text());

    assert!(project.call(BASH, json!({ "timeout": 10 })).await.is_err());
}

#[tokio::test]
async fn command_outlasting_its_wait_becomes_a_job_that_reports() {
    let project = Project::open();

    let reply = project
        .call(
            BASH,
            json!({ "command": "echo begun; sleep 3; echo finished", "timeout": 1000 }),
        )
        .await
        .expect("call input should parse");
    assert!(!reply.is_failed(), "{}", reply.text());
    assert!(reply.text().contains("job 1"), "{}", reply.text());
    assert!(reply.text().ends_with("begun"), "{}", reply.text());

    let ended = project.toolbox().jobs().notices().wait().await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(ended[0].text().contains("exited 0"), "{}", ended[0].text());
    let output = project
        .call(JOB, json!({ "action": "output", "id": 1 }))
        .await
        .expect("call input should parse");
    assert!(output.text().ends_with("finished"), "{}", output.text());
}

#[tokio::test]
async fn long_output_is_saved_to_log() {
    let project = Project::open();

    let reply = project
        .call(BASH, json!({ "command": "seq 1 20000" }))
        .await
        .expect("call input should parse");

    assert!(reply.text().starts_with("1\n2\n"), "{}", reply.text());
    assert!(reply.text().contains("truncated"), "{}", reply.text());
    assert!(reply.text().contains(".rikka/tmp/"), "{}", reply.text());
    assert!(project.only_log().ends_with("20000\n"));
}

struct Held {
    command: String,
    began: std::sync::mpsc::Receiver<()>,
    ended: std::sync::mpsc::Receiver<()>,
}

impl Held {
    fn within(project: &Project) -> Held {
        let held = project.at("held");
        let made = std::process::Command::new("mkfifo")
            .arg(&held)
            .status()
            .expect("failed to run mkfifo");
        assert!(made.success());
        let command = format!("exec 3> {}; echo >&3; sleep 30", held.display());
        let (begins, began) = std::sync::mpsc::channel();
        let (ends, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut pipe = std::fs::File::open(held).expect("failed to open the fifo");
            pipe.read_exact(&mut [0]).expect("failed to read the fifo");
            let _ = begins.send(());
            pipe.read_to_end(&mut Vec::new())
                .expect("failed to read the fifo");
            let _ = ends.send(());
        });
        Held {
            command,
            began,
            ended,
        }
    }

    fn expect_begun(&self) {
        self.began
            .recv_timeout(PATIENCE)
            .expect("the command never began");
    }

    fn expect_ended(&self) {
        self.ended
            .recv_timeout(PATIENCE)
            .expect("the command carried on");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_tools_ends_a_background_command() {
    let project = Project::open();
    let held = Held::within(&project);
    project
        .call(BASH, json!({ "command": held.command, "background": true }))
        .await
        .expect("call input should parse");
    held.expect_begun();

    drop(project);

    held.expect_ended();
}

#[tokio::test]
async fn ending_the_commands_waits_for_no_task() {
    let project = Project::open();
    let held = Held::within(&project);
    project
        .call(BASH, json!({ "command": held.command, "background": true }))
        .await
        .expect("call input should parse");
    held.expect_begun();

    end_commands();

    held.expect_ended();
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_call_kills_command() {
    let project = Project::open();
    let held = Held::within(&project);

    let outcome = tokio::time::timeout(
        Duration::from_millis(200),
        project.call(BASH, json!({ "command": held.command })),
    )
    .await;

    assert!(
        outcome.is_err(),
        "the command ended before it was let go of"
    );
    held.expect_ended();
    assert_eq!(project.toolbox().jobs().running(), 0);
}

#[tokio::test]
async fn an_ended_job_holds_no_file_open() {
    let project = Project::open();
    project
        .call(BASH, json!({ "command": "echo done", "background": true }))
        .await
        .expect("call input should parse");
    project.toolbox().jobs().notices().wait().await;

    let log = project.logged().pop().expect("a background job is logged");
    let open = std::fs::read_dir("/proc/self/fd")
        .expect("this process lists its files")
        .flatten()
        .filter_map(|held| std::fs::read_link(held.path()).ok())
        .any(|held| held == log);
    assert!(!open, "{} is still open", log.display());
    assert_eq!(project.only_log(), "done\n");
}
