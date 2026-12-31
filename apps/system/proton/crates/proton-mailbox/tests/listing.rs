use std::ops::Range;

use proton_mailbox::{Ask, Kind, Listing, Mailbox, Row};
use rikka_proton_mail::{Event, MessageMetadata, SystemLabel};

const NEWEST: i64 = 1_700_000_000;

fn message(number: usize) -> MessageMetadata {
    let time = NEWEST - i64::try_from(number).expect("small number");
    serde_json::from_str(&format!(
        r#"{{"ID":"message-{number}","ConversationID":"thread-1","Subject":"Lunch","Unread":1,
            "Sender":{{"Address":"ana@proton.me","Name":"Ana"}},
            "ToList":[{{"Address":"me@proton.me","Name":"Me"}}],
            "Time":{time},"NumAttachments":1,"LabelIDs":["0","5"],"Size":2048}}"#,
    ))
    .expect("a message decodes")
}

fn event(body: &str) -> Event {
    serde_json::from_str(body).expect("an event decodes")
}

fn listing(numbers: impl IntoIterator<Item = usize>, more: bool) -> Listing {
    Listing {
        rows: numbers
            .into_iter()
            .map(|number| Row::of_message(&message(number), false))
            .collect(),
        more,
    }
}

fn inbox() -> Ask {
    Ask::new(SystemLabel::Inbox.id(), Kind::Inbox, false)
}

fn ids(mailbox: &Mailbox) -> Vec<String> {
    mailbox
        .rows()
        .iter()
        .map(|row| row.id.as_str().to_owned())
        .collect()
}

fn names(numbers: impl IntoIterator<Item = usize>) -> Vec<String> {
    numbers
        .into_iter()
        .map(|number| format!("message-{number}"))
        .collect()
}

fn read_through(pages: Range<u32>) -> Mailbox {
    let mut mailbox = Mailbox::new();
    for page in pages {
        let first = page as usize * 50;
        mailbox.apply_listing(listing(first..first + 50, true), &inbox().at_page(page));
    }
    mailbox
}

#[test]
fn next_page_appends_rows() {
    let mut mailbox = Mailbox::new();
    mailbox.apply_listing(listing([1], true), &inbox());

    mailbox.apply_listing(listing([1, 2], false), &inbox().at_page(1));

    assert_eq!(ids(&mailbox), names([1, 2]));
    assert!(!mailbox.has_more());
}

#[test]
fn renewed_first_page_keeps_older_rows() {
    let mut mailbox = read_through(0..3);
    let removed = mailbox.rows()[120].id.clone();
    mailbox.remove(&[removed]);

    mailbox.apply_listing(
        listing((0..51).filter(|number| *number != 7), true),
        &inbox(),
    );

    let kept = (0..150).filter(|number| ![7, 120].contains(number));
    assert_eq!(ids(&mailbox), names(kept));
    assert!(mailbox.has_more());
    assert_eq!(mailbox.next_page(), 2);
}

#[test]
fn first_page_replaces_other_listings() {
    type Change = fn(&mut Mailbox);
    let cases: [(&str, Change, Ask); 3] = [
        ("other query", |_| {}, inbox().looking_for("lunch")),
        ("other grouping", Mailbox::forget_listings, inbox()),
        (
            "other folder",
            |mailbox| mailbox.show(SystemLabel::Archive.id()),
            Ask::new(SystemLabel::Archive.id(), Kind::Archive, false),
        ),
    ];
    for (case, change, ask) in cases {
        let mut mailbox = read_through(0..2);
        change(&mut mailbox);

        mailbox.apply_listing(listing(0..50, true), &ask);

        assert_eq!(ids(&mailbox), names(0..50), "{case}");
        assert_eq!(mailbox.next_page(), 1, "{case}");
    }
}

#[test]
fn last_page_at_once_ends_the_list() {
    let mut mailbox = read_through(0..2);

    mailbox.apply_listing(listing(0..3, false), &inbox());

    assert_eq!(ids(&mailbox), names(0..3));
    assert!(!mailbox.has_more());
}

#[test]
fn page_without_news_is_not_asked_again() {
    let mut mailbox = read_through(0..2);
    let removed = mailbox.rows()[0].id.clone();
    mailbox.remove(&[removed]);
    assert_eq!(mailbox.next_page(), 1);

    mailbox.apply_listing(listing(50..100, true), &inbox().at_page(1));

    assert_eq!(mailbox.next_page(), 2);
}

#[test]
fn message_event_reloads_listing() {
    let mut mailbox = read_through(0..1);

    let invalidation = mailbox.apply_event(
        &event(
            r#"{"EventID":"event-2","Messages":[
                {"ID":"message-1","Action":2},{"ID":"message-2","Action":0}]}"#,
        ),
        false,
    );

    assert!(invalidation.listing);
    assert!(invalidation.folders);
    assert_eq!(ids(&mailbox), names((0..50).filter(|number| *number != 2)));
}
