use files_core::{Arrangement, Entry, Location, Sorting};
use rikka_file_operations::EntryKind;
use rikka_mime::MimeType;

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        location: Location::from_path(format!("/folder/{name}")),
        name: name.to_owned(),
        kind,
        mime: MimeType::well_known("text/plain"),
        size: 0,
        modified: None,
        created: None,
        mode: 0,
        hidden: false,
        link: None,
    }
}

#[test]
fn arranged_companions_follow_their_entries() {
    let entries = vec![
        entry("file10", EntryKind::File),
        entry("file2", EntryKind::File),
        entry("sub", EntryKind::Directory),
    ];
    let arrangement = Sorting::new().arrange(&entries);

    assert_eq!(
        arrangement.apply(vec!["ten", "two", "folder"]),
        ["folder", "two", "ten"]
    );
    assert_eq!(arrangement.places(), [Some(2), Some(1), Some(0)]);
    let mut sorted = entries.clone();
    Sorting::new().apply(&mut sorted);
    assert_eq!(arrangement.apply(entries), sorted);
    assert!(!arrangement.is_unchanged());
    assert!(Sorting::new().arrange(&sorted).is_unchanged());
}

#[test]
fn kept_items_close_up() {
    let arrangement = Arrangement::keeping(4, |index| index != 1);

    assert_eq!(arrangement.apply(vec!['a', 'b', 'c', 'd']), ['a', 'c', 'd']);
    assert_eq!(arrangement.places(), [Some(0), None, Some(1), Some(2)]);
    assert!(!arrangement.is_unchanged());
    assert!(Arrangement::keeping(2, |_| true).is_unchanged());
}
