use ade_thread::{Opening, Store, Thread};
use rikka_test_llm::Scripted;

use crate::support::connected_model;

const ASKED: &str = "please tell me why the sky is blue";

fn answered() -> Thread {
    let mut thread = Thread::new();
    thread.push_ask(ASKED);
    thread.answer("Shorter waves scatter more.", Vec::new());
    thread
}

#[tokio::test]
async fn a_model_titles_the_thread_once_after_its_first_answer() {
    let scripted = Scripted::new();
    scripted.says("\n\"Why the sky is blue\"\nIt is about light.");
    let mut thread = answered();

    let title = Opening::of(&thread)
        .expect("the thread was answered")
        .title(&connected_model(&scripted))
        .await
        .expect("the model answers")
        .expect("the answer holds a title");
    thread.accept_title(&title);

    assert_eq!(thread.title(), "Why the sky is blue");
    assert!(Opening::of(&thread).is_none());
}

#[test]
fn the_title_the_person_chose_is_kept_as_written() {
    for (typed, kept) in [
        ("  Physics homework ", "Physics homework"),
        ("#123 の修正", "#123 の修正"),
        ("「設計」と「実装」", "「設計」と「実装」"),
        ("one\ntwo", "one"),
    ] {
        let mut thread = answered();
        thread.rename(typed);
        assert!(Opening::of(&thread).is_none(), "{typed:?}");
        thread.accept_title("Why the sky is blue");
        thread.rename("   ");
        assert_eq!(thread.title(), kept);
    }
}

#[test]
fn a_reopened_thread_knows_who_titled_it() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let mut thread = answered();
    thread.rename("Physics homework");
    let id = thread.id().to_owned();
    let store = Store::open(folder.path()).expect("the store opens");
    store.keep(&thread);
    drop(store);

    let mut reopened = Store::open(folder.path())
        .and_then(|store| store.read(&id))
        .expect("the thread was kept");
    reopened.accept_title("Why the sky is blue");

    assert_eq!(reopened.title(), "Physics homework");
}

#[test]
fn only_the_first_exchange_is_an_opening() {
    let mut thread = Thread::new();
    assert!(Opening::of(&thread).is_none());
    thread.push_ask(ASKED);
    assert!(Opening::of(&thread).is_none());

    let mut thread = answered();
    thread.push_ask("and sunsets?");
    thread.answer("The way is longer.", Vec::new());
    assert!(Opening::of(&thread).is_none());
}
