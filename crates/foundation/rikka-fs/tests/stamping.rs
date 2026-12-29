use std::fs;

use rikka_fs::{Stamp, replace};

#[test]
fn a_file_put_in_the_place_of_another_has_another_stamp() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("note");
    assert_eq!(Stamp::of(&path).unwrap(), None);

    fs::write(&path, "one").unwrap();
    let first = Stamp::of(&path).unwrap();
    assert!(first.is_some());
    assert_eq!(Stamp::of(&path).unwrap(), first);

    replace(&path, "two").unwrap();
    assert_ne!(Stamp::of(&path).unwrap(), first);
}
