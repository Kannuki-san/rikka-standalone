use std::path::Path;
use std::sync::Arc;

use ade_thread::{Answer, CallResult, Reply, Script, Store, Thread};
use rikka_llm::json;

fn asked(text: &str) -> Thread {
    let mut thread = Thread::new();
    thread.push_ask(text);
    thread
}

fn kept(folder: &Path, thread: &Thread) {
    let store = Store::new(folder);
    store.keep(thread);
}

fn step(answer: &mut Answer, said: &str, output: &str) {
    let id: Arc<str> = Arc::from(format!("call after {said}"));
    for reply in [
        Reply::Delta(said.to_owned()),
        Reply::Started {
            id: Arc::clone(&id),
            tool: Arc::from("Bash"),
            input: Arc::new(json!({ "command": "ls" })),
        },
        Reply::Finished {
            id,
            result: CallResult {
                output: Arc::from(output),
                ..CallResult::default()
            },
        },
        Reply::TurnFinished { context_tokens: 0 },
    ] {
        answer.apply(&reply);
    }
}

#[test]
fn only_what_was_said_is_read() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let mut thread = asked("look around");
    let mut answer = Answer::new("scripted");
    step(&mut answer, "Listing the folder.", "a listing nobody said");
    answer.apply(&Reply::Delta("There is one file.".to_owned()));
    let (text, rounds) = answer.finish();
    thread.answer(text, rounds);
    thread.compact("a summary nobody said");
    kept(folder.path(), &thread);

    let mut script = Script::of(folder.path(), thread.id());
    script.refresh().expect("journal should be readable");

    assert_eq!(
        script.spoken(),
        ["look around", "Listing the folder.", "There is one file."]
    );
}

#[test]
fn a_running_answer_is_followed_until_it_settles() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let store = Store::new(folder.path());
    let mut thread = asked("look around");
    let keep = |thread: &Thread| {
        store.keep(thread);
        store
            .read(thread.id())
            .expect("conversation should read back");
    };
    keep(&thread);
    let mut script = Script::of(folder.path(), thread.id());
    script.refresh().expect("journal should be readable");
    assert_eq!(script.spoken(), ["look around"]);

    let mut answer = Answer::new("scripted");
    for said in ["First. ", "Second. "] {
        step(&mut answer, said, "output");
        let (text, rounds) = answer.finished();
        thread.answer_partial(text, rounds);
        keep(&thread);
        let same = script.refresh().expect("journal should be readable");
        assert_eq!(same, 1, "the settled question is not read again");
        assert_eq!(script.spoken().last().map(String::as_str), Some(said));
    }
    answer.apply(&Reply::Delta("Do".to_owned()));
    let (text, rounds) = answer.finished();
    thread.answer_partial(text, rounds);
    keep(&thread);
    answer.apply(&Reply::Delta("ne.".to_owned()));
    let (text, rounds) = answer.finish();
    thread.answer(text, rounds);
    keep(&thread);
    script.refresh().expect("journal should be readable");

    let mut fresh = Script::of(folder.path(), thread.id());
    fresh.refresh().expect("journal should be readable");
    assert_eq!(
        script.spoken(),
        ["look around", "First. ", "Second. ", "Done."]
    );
    assert_eq!(fresh.spoken(), script.spoken());
    let all = script.spoken().len();
    assert_eq!(
        script.refresh().expect("journal should be readable"),
        all,
        "an unchanged journal keeps everything"
    );
}

#[test]
fn a_rewritten_thread_is_read_from_its_start() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let mut thread = asked("the first wording");
    thread.answer("the first answer", Vec::new());
    kept(folder.path(), &thread);
    let mut script = Script::of(folder.path(), thread.id());
    script.refresh().expect("journal should be readable");

    let first = thread.all_turns()[0].stamp();
    assert!(thread.rewind(first), "the first turn should be found");
    thread.push_ask("another wording");
    thread.answer("another answer that is longer than before", Vec::new());
    kept(folder.path(), &thread);

    assert_eq!(script.refresh().expect("journal should be readable"), 0);
    assert_eq!(
        script.spoken(),
        [
            "another wording",
            "another answer that is longer than before"
        ]
    );
}

#[test]
fn a_deleted_thread_has_said_nothing() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let thread = asked("something private");
    kept(folder.path(), &thread);
    let mut script = Script::of(folder.path(), thread.id());
    script.refresh().expect("journal should be readable");

    let store = Store::new(folder.path());
    store.discard(thread.id());
    drop(store);

    assert_eq!(script.refresh().expect("journal should be readable"), 0);
    assert!(script.spoken().is_empty());
}
