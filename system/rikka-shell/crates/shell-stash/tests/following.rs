use rikka_open::path_to_uri;

use crate::support::{UNNAMED, dragged, file, open, reopened, wait_for};

#[test]
fn deleted_files_leave_and_restored_ones_return() {
    let folder = tempfile::tempdir().unwrap();
    let [kept, gone] = ["kept.txt", "gone.txt"].map(|name| {
        let path = folder.path().join(name);
        std::fs::write(&path, name).unwrap();
        path
    });
    let stash = open();
    assert!(stash.take_in(&dragged(&[&kept, &gone]), UNNAMED));

    std::fs::remove_file(&gone).unwrap();
    wait_for(&stash, &[&kept]);
    std::fs::write(&gone, "back").unwrap();
    wait_for(&stash, &[&kept, &gone]);

    std::fs::remove_file(&gone).unwrap();
    wait_for(&stash, &[&kept]);
    let stash = reopened(stash);
    wait_for(&stash, &[&kept]);
}

#[test]
fn renamed_files_are_followed() {
    let folder = tempfile::tempdir().unwrap();
    let draft = folder.path().join("draft.txt");
    let report = folder.path().join("report.txt");
    std::fs::write(&draft, "text").unwrap();
    let stash = open();
    assert!(stash.take_in(&dragged(&[&draft]), UNNAMED));

    std::fs::rename(&draft, &report).unwrap();
    wait_for(&stash, &[&report]);

    let stash = reopened(stash);
    wait_for(&stash, &[&report]);
}

#[test]
fn files_of_an_absent_drive_return_with_it() {
    let outside = tempfile::tempdir().unwrap();
    let note = outside.path().join("note.txt");
    let drive = outside.path().join("drive");
    let photo = drive.join("photo.txt");
    std::fs::write(&note, "note").unwrap();
    let held = format!(
        r#"[{{"file":"{}","drive":"{}"}}]"#,
        path_to_uri(&photo),
        path_to_uri(&drive)
    );
    std::fs::write(file().path(), held).unwrap();
    let stash = open();
    assert!(stash.take_in(&dragged(&[&note]), UNNAMED));
    wait_for(&stash, &[&note]);

    std::fs::create_dir(&drive).unwrap();
    let stash = reopened(stash);
    wait_for(&stash, &[&note]);
    std::fs::write(&photo, "photo").unwrap();

    wait_for(&stash, &[&note, &photo]);
}
