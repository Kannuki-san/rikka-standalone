use std::time::Duration;

use ade_thread::{Ask, Call, SideEffect, Speaker, Store, Thread};
use ade_tools::{BASH, WRITE};
use rikka_llm::json;
use rikka_test_llm::Scripted;

use crate::support::{Watched, connected_model, project, tool};

#[tokio::test]
async fn message_sent_mid_run_counts_from_when_it_was_sent() {
    let (_folder, assistant) = project();
    let threads = tempfile::tempdir().expect("temp dir should be created");
    let scripted = Scripted::new();
    scripted.says("Hello.").says("Hello again.");

    let store = Store::new(threads.path());
    let mut watched = Watched::new(assistant);
    watched.desk.keep_in(store.clone());
    let replies = watched
        .desk
        .ask(connected_model(&scripted), "hi")
        .expect("agent should build");
    tokio::time::sleep(Duration::from_millis(2)).await;
    let ask = Ask::new("and again");
    let sent_at = ask.sent_at();
    assert!(watched.desk.thread().sent_at() < sent_at);
    watched.desk.interject(ask).expect("run should take it");
    assert_eq!(watched.desk.thread().sent_at(), sent_at);

    tokio::time::sleep(Duration::from_millis(2)).await;
    watched.drive(replies).await;
    let thread = watched.desk.thread();
    assert!(
        thread
            .turns()
            .iter()
            .any(|turn| turn.speaker() == Speaker::User && turn.at() > sent_at),
        "the model hears it later than it was sent"
    );
    assert_eq!(thread.sent_at(), sent_at);
    let read = store
        .read(thread.id())
        .expect("conversation should read back");
    assert_eq!(read.sent_at(), sent_at);
}

#[tokio::test]
async fn rewind_drops_later_turns_and_restores_files() {
    let (folder, assistant) = project();
    let threads = tempfile::tempdir().expect("temp dir should be created");
    let scripted = Scripted::new();
    scripted
        .asks(
            &tool(WRITE),
            json!({ "path": "a.txt", "content": "changed\n" }),
        )
        .says("Rewrote it.");

    let store = Store::new(threads.path());
    let mut watched = Watched::new(assistant);
    watched.desk.keep_in(store.clone());
    let replies = watched
        .desk
        .ask(connected_model(&scripted), "change a.txt")
        .expect("agent should build");
    watched.drive(replies).await;

    let path = folder.path().join("a.txt");
    assert_eq!(
        std::fs::read_to_string(&path).expect("file should be readable"),
        "changed\n"
    );
    let history = store.history(watched.desk.thread().id());
    let turn = &watched.desk.thread().turns()[0];
    let (stamp, at) = (turn.stamp(), turn.at());
    let changed = history.changed_since(at).expect("history should read");
    assert_eq!(changed.len(), 1);
    assert!(changed[0].ends_with("a.txt"));

    assert!(watched.desk.thread_mut().rewind(stamp));
    let thread: &Thread = watched.desk.thread();
    assert!(thread.turns().is_empty());
    assert!(thread.title().is_empty());
    let rewound = history.rewind(at).expect("history should read");
    assert_eq!(rewound.restored.len(), 1);
    assert!(rewound.failed.is_empty());
    assert_eq!(
        std::fs::read_to_string(&path).expect("file should be readable"),
        "hello\n"
    );

    watched.desk.keep();
    let id = watched.desk.thread().id().to_owned();
    drop(watched);
    drop(store);
    let read = Store::new(threads.path())
        .read(&id)
        .expect("conversation should read back");
    assert!(read.turns().is_empty());
    assert!(
        Store::new(threads.path())
            .history(&id)
            .changed_since(0)
            .expect("history should read")
            .is_empty()
    );
}

fn changed_files(thread: &Thread) -> Vec<Vec<String>> {
    let files = |call: &Call| {
        call.detail()
            .and_then(SideEffect::command_changes)
            .into_iter()
            .flat_map(|changes| &changes.files)
            .map(|file| file.path.clone())
            .collect()
    };
    thread
        .turns()
        .iter()
        .flat_map(|turn| {
            let body = turn.body();
            let calls = body.rounds().iter().flat_map(|round| round.calls());
            calls.map(files).collect::<Vec<_>>()
        })
        .collect()
}

#[tokio::test]
async fn commands_show_their_changes_and_only_awaited_ones_rewind() {
    let (folder, assistant) = project();
    let threads = tempfile::tempdir().expect("temp dir should be created");
    let go = threads.path().join("go");
    let made = std::process::Command::new("mkfifo")
        .arg(&go)
        .status()
        .expect("failed to run mkfifo");
    assert!(made.success());
    let scripted = Scripted::new();
    scripted
        .asks(
            &tool(BASH),
            json!({ "command": "sed -i s/hello/changed/ a.txt" }),
        )
        .asks(
            &tool(BASH),
            json!({
                "command": format!("cat {}; echo late > late.txt", go.display()),
                "background": true
            }),
        )
        .says("It is running.")
        .says("Still running.");

    let store = Store::new(threads.path().join("kept"));
    let mut watched = Watched::new(assistant);
    watched.desk.keep_in(store.clone());
    for ask in ["change a.txt", "and now?"] {
        let replies = watched
            .desk
            .ask(connected_model(&scripted), ask)
            .expect("agent should build");
        watched.drive(replies).await;
    }
    let id = watched.desk.thread().id().to_owned();
    let kept = store.read(&id).expect("conversation should read back");
    assert_eq!(changed_files(&kept), [vec!["a.txt"], vec![]]);

    std::fs::write(&go, "").expect("the command reads on");
    watched
        .hear_until(|desk| {
            changed_files(desk.thread())
                .iter()
                .all(|files| !files.is_empty())
        })
        .await;

    let kept = store.read(&id).expect("conversation should read back");
    assert_eq!(changed_files(&kept), [["a.txt"], ["late.txt"]]);
    let history = store.history(&id);
    let first = watched.desk.thread().turns()[0].at();
    history.rewind(first).expect("history should read");
    let read = |name: &str| {
        std::fs::read_to_string(folder.path().join(name)).expect("file should be readable")
    };
    assert_eq!(read("a.txt"), "hello\n");
    assert_eq!(read("late.txt"), "late\n");
}
