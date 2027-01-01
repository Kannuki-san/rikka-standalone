use std::path::Path;

use rikka_image::{ColorType, Image, Png};
use rikka_mime::Family;
use rikka_types::Size;
use rikka_ui::Offer;

use crate::support::{PNG, UNNAMED, dragged, offered, open, paths, reopened, wait_for};

#[test]
fn newest_files_come_first_and_only_once() {
    let folder = tempfile::tempdir().unwrap();
    let [one, two, three] = ["one.txt", "two.txt", "three.txt"].map(|name| {
        let path = folder.path().join(name);
        std::fs::write(&path, name).unwrap();
        path
    });
    let stash = open();

    assert!(stash.take_in(&dragged(&[&one, &two]), UNNAMED));
    assert!(stash.take_in(&dragged(&[&three, &two, &three]), UNNAMED));

    assert_eq!(paths(&stash.items()), [three, two, one]);
}

#[test]
fn held_files_survive_a_restart_until_they_are_released() {
    let folder = tempfile::tempdir().unwrap();
    let sub = folder.path().join("報告 100%");
    let note = folder.path().join("note.txt");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(&note, "note").unwrap();
    let stash = open();
    assert!(stash.take_in(&dragged(&[&sub, &note]), UNNAMED));

    let stash = reopened(stash);
    wait_for(&stash, &[&sub, &note]);
    assert_eq!(stash.items()[0].family(), Family::Folder);

    stash.release(&[note.as_path().into()]);
    let stash = reopened(stash);
    wait_for(&stash, &[&sub]);
    assert!(note.exists(), "releasing a file deleted it");
}

#[test]
fn an_offer_without_files_or_pictures_is_refused() {
    let stash = open();
    let missing = Path::new("/nowhere/at/all.txt");

    let refused = [
        dragged(&[missing]),
        offered(Offer::uris(&["https://example.org/cat.png"])),
        offered(Offer::text("words")),
        offered(Offer::new().with("image/png", b"not a picture".as_slice())),
    ];
    for offer in refused {
        assert!(!stash.take_in(&offer, UNNAMED), "took {offer:?}");
    }

    assert!(stash.items().is_empty());
}

#[test]
fn dragged_pictures_become_files_under_safe_names() {
    let cases = [
        ("application/octet-stream;name=\"cat.png\"", "cat.png"),
        ("application/octet-stream;name=\"cat.png\"", "cat (2).png"),
        (
            "application/octet-stream;name=\"../../a \\\"b\\\".PNG\"",
            "a \"b\".PNG",
        ),
        ("application/octet-stream;name=\"photo.jpg\"", "photo.png"),
        ("image/png", "Picture.png"),
    ];
    let stash = open();

    for (mime, name) in cases {
        let offer = Offer::uris(&["https://example.org/cat"]).with(mime, PNG);
        assert!(stash.take_in(&offered(offer), UNNAMED), "refused {mime}");
        let item = stash.items()[0].clone();
        assert_eq!(item.name(), name);
        assert_eq!(item.family(), Family::Image);
        assert_eq!(std::fs::read(item.path()).unwrap(), PNG);
    }
}

#[test]
fn a_saved_picture_outlives_being_taken_out_but_not_being_discarded() {
    let stash = open();
    let picture = || offered(Offer::new().with("image/png", PNG));
    assert!(stash.take_in(&picture(), UNNAMED));
    let taken = stash.items()[0].path().clone();
    stash.release(std::slice::from_ref(&taken));
    assert!(taken.exists());

    assert!(stash.take_in(&picture(), UNNAMED));
    let unwanted = stash.items()[0].path().clone();
    stash.discard(&unwanted);

    assert!(!unwanted.exists());
    assert!(stash.items().is_empty());
}

#[test]
fn discarding_someone_elses_file_leaves_it_alone() {
    let folder = tempfile::tempdir().unwrap();
    let note = folder.path().join("note.txt");
    std::fs::write(&note, "note").unwrap();
    let stash = open();
    assert!(stash.take_in(&dragged(&[&note]), UNNAMED));

    stash.discard(&note.as_path().into());
    assert!(note.exists());
    assert!(stash.items().is_empty());

    assert!(stash.take_in(&dragged(&[&note]), UNNAMED));
    stash.clear();
    assert!(note.exists());
    assert!(stash.items().is_empty());
}

#[test]
fn a_picture_reusing_a_name_gets_a_preview_of_its_own() {
    let stash = open();
    let take = |width| {
        let picture = Image::new(width, 20, ColorType::Rgb8).unwrap();
        let bytes = picture.encode(Png).unwrap();
        assert!(stash.take_in(&offered(Offer::new().with("image/png", bytes)), UNNAMED));
        let item = stash.items()[0].clone();
        let preview = item.preview().expect("a preview").clone();
        assert_eq!(preview.pixels(), Size::new(width as f32, 20.0));
        stash.discard(item.path());
        (item.path().clone(), preview.source().key())
    };

    let (first, second) = (take(40), take(30));

    assert_eq!(first.0, second.0);
    assert_ne!(first.1, second.1);
}
