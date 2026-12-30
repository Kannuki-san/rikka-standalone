use std::path::Path;
use std::sync::Arc;

use ade_search::{Excerpt, Index, Query, Subject};
use ade_thread::{Store, Thread};

fn conversation(messages: &[&str]) -> Thread {
    let mut thread = Thread::new();
    for pair in messages.chunks(2) {
        thread.push_ask(pair[0]);
        if let Some(answer) = pair.get(1) {
            thread.answer(*answer, Vec::new());
        }
    }
    thread
}

fn keep(folder: &Path, threads: &[&Thread]) {
    let store = Store::new(folder);
    for thread in threads {
        store.keep(thread);
    }
}

fn subject(folder: &Path, thread: &Thread, title: &str) -> Subject {
    Subject {
        store: Arc::from(folder),
        thread: thread.id().to_owned(),
        title: title.to_owned(),
    }
}

fn marked(excerpt: &Excerpt) -> Vec<&str> {
    excerpt
        .marks()
        .iter()
        .map(|at| &excerpt.text()[at.clone()])
        .collect()
}

#[test]
fn the_newest_message_with_every_word_is_shown() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let blur = conversation(&[
        "The glass blur is broken",
        "I fixed the blur.",
        "Now the glass flickers and the Blur is gone",
        "Looking into it.",
    ]);
    let other = conversation(&["Only glass here", "And only blur here"]);
    keep(folder.path(), &[&blur, &other]);

    let found = Index::default().search(
        vec![
            subject(folder.path(), &blur, "Rendering"),
            subject(folder.path(), &other, "Rendering"),
        ],
        &Query::new("blur glass"),
    );

    let excerpt = found[0].as_ref().expect("both words are in one message");
    assert_eq!(
        excerpt.text(),
        "Now the glass flickers and the Blur is gone"
    );
    assert_eq!(marked(excerpt), ["glass", "Blur"]);
    assert_eq!(found[1], None, "words in different messages do not count");
}

#[test]
fn the_title_can_hold_some_of_the_words() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let thread = conversation(&["It hangs on resume", "Fixed."]);
    keep(folder.path(), &[&thread]);
    let mut index = Index::default();
    let mut find = |typed: &str| {
        index
            .search(
                vec![subject(folder.path(), &thread, "Lock screen")],
                &Query::new(typed),
            )
            .remove(0)
    };

    let excerpt = find("lock resume").expect("the title has one word and a message the other");
    assert_eq!(marked(&excerpt), ["resume"]);
    assert_eq!(find("lock screen"), None, "no message has a word of it");
    assert_eq!(find("lock suspend"), None);
    assert_eq!(find(""), None);
}

#[test]
fn an_excerpt_is_one_line_that_starts_near_the_match() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let cases = [
        (
            "Intro\n\n## The **sharp** `needle` is\n   here",
            "The sharp needle is here",
        ),
        (
            "A rather long sentence that leads up to the needle in the end",
            "…that leads up to the needle in the end",
        ),
        (
            "とても長い前置きがここにずっと続いていて最後のほうにようやくneedleが出てくる",
            "…置きがここにずっと続いていて最後のほうにようやくneedleが出てくる",
        ),
        (
            "ｶﾞﾗｽ ①②③ ㍿\nthe Ｎｅｅｄｌｅ is here",
            "the Ｎｅｅｄｌｅ is here",
        ),
    ];
    for (message, expected) in cases {
        let thread = conversation(&[message]);
        keep(folder.path(), &[&thread]);
        let found = Index::default().search(
            vec![subject(folder.path(), &thread, "")],
            &Query::new("needle"),
        );
        let excerpt = found[0].as_ref().expect("the message has the word");
        assert_eq!(excerpt.text(), expected);
        assert_eq!(marked(excerpt).len(), 1, "{expected}");
    }
}

#[test]
fn an_excerpt_keeps_the_markup_that_was_looked_for() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let thread = conversation(&["Expand `*.rs` first"]);
    keep(folder.path(), &[&thread]);

    let found = Index::default().search(
        vec![subject(folder.path(), &thread, "")],
        &Query::new("*.rs"),
    );

    let excerpt = found[0].as_ref().expect("the message has the word");
    assert_eq!(excerpt.text(), "Expand *.rs first");
    assert_eq!(marked(excerpt), ["*.rs"]);
}

#[test]
fn later_searches_follow_the_threads() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let mut grown = conversation(&["first words", "an answer"]);
    let deleted = conversation(&["first words too"]);
    keep(folder.path(), &[&grown, &deleted]);
    let subjects = vec![
        subject(folder.path(), &grown, ""),
        subject(folder.path(), &deleted, ""),
    ];
    let mut index = Index::default();
    let before = index.search(subjects.clone(), &Query::new("first"));
    assert!(before.iter().all(Option::is_some));

    grown.push_ask("later words");
    let store = Store::new(folder.path());
    store.keep(&grown);
    store.discard(deleted.id());
    drop(store);

    let after = index.search(subjects.clone(), &Query::new("later"));
    assert!(after[0].is_some(), "what was added is found");
    let after = index.search(subjects, &Query::new("first"));
    assert!(after[0].is_some(), "what was there is still found");
    assert_eq!(after[1], None, "a deleted thread is not");
}
