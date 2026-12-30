use ade_chat::{Draft, Drafts, mentioned};
use ade_thread::Attachment;
use rikka_llm::Media;
use rikka_ui::TextDocument;

#[test]
fn late_attachments_join_the_draft_of_their_own_conversation() {
    let note = Attachment::new("note.txt", Media::PlainText, *b"kept").expect("a text");
    let mut drafts = Drafts::default();
    drafts.stash(
        "asked",
        Draft::new(TextDocument::new("see "), vec![note.clone()]),
    );

    drafts.add("asked", vec![note.clone()], Some("@src"));
    drafts.add("empty", vec![note.clone()], None);
    drafts.add("nothing", Vec::new(), None);

    let asked = drafts.restore("asked").expect("a draft");
    assert!(asked.text.text().contains("@src") && asked.text.text().contains("see "));
    assert_eq!(asked.attached, [note.clone(), note.clone()]);
    assert_eq!(drafts.restore("empty").expect("a draft").attached, [note]);
    assert!(drafts.restore("nothing").is_none());
}

#[test]
fn sent_draft_lists_mentions_once() {
    for (draft, paths) in [
        (
            "compare @a/one.rs with @\"b/two three.rs\", and @a/one.rs again",
            vec!["a/one.rs", "b/two three.rs"],
        ),
        ("@src/main.rs, and more", vec!["src/main.rs"]),
        ("see @\"odd @ name.md\"", vec!["odd @ name.md"]),
        (
            "@ドキュメント/はじめに.md",
            vec!["ドキュメント/はじめに.md"],
        ),
        ("someone@example.com and a bare @ sign", vec![]),
    ] {
        assert_eq!(mentioned(draft), paths, "{draft}");
    }
}
