use std::fs;
use std::path::Path;

use rikka_landlock::{Access, Landlock};

fn limited(limits: Landlock, tried: impl FnOnce() + Send) {
    std::thread::scope(|scope| {
        let tries = scope.spawn(move || {
            if limits.apply().expect("the limits begin") {
                tried();
            }
        });
        tries.join().expect("the limits hold");
    });
}

fn folders(root: &Path) -> [std::path::PathBuf; 3] {
    ["open", "seen", "shut"].map(|name| {
        let folder = root.join(name);
        fs::create_dir(&folder).expect("a folder");
        fs::write(folder.join("note"), "words").expect("a file");
        folder
    })
}

#[test]
fn only_allowed_places_can_be_touched() {
    let root = tempfile::tempdir().expect("a folder");
    let [open, seen, shut] = folders(root.path());
    let limits = Landlock::new()
        .allow(&open, Access::Change)
        .allow(seen.join("note"), Access::Read)
        .allow(root.path().join("missing"), Access::Read);
    limited(limits, || {
        fs::write(open.join("new"), "more").expect("a new file");
        fs::rename(open.join("new"), open.join("note")).expect("a file put in place");
        fs::create_dir(open.join("inner")).expect("a folder inside");
        assert_eq!(fs::read(seen.join("note")).expect("readable"), b"words");
        assert!(fs::write(seen.join("note"), "changed").is_err());
        assert!(fs::read_dir(&seen).is_err());
        assert!(fs::read(shut.join("note")).is_err());
        assert!(fs::read(open.join("../shut/note")).is_err());
        assert!(std::os::unix::fs::symlink(&shut, open.join("link")).is_err());
    });
}

#[test]
fn reading_stays_free_when_only_changes_are_limited() {
    let root = tempfile::tempdir().expect("a folder");
    let [open, _, shut] = folders(root.path());
    limited(
        Landlock::against_changes().allow(&open, Access::Add),
        || {
            assert!(fs::read(shut.join("note")).is_ok());
            assert!(fs::write(shut.join("note"), "changed").is_err());
            fs::write(open.join("new"), "more").expect("a new file");
            assert!(fs::remove_file(open.join("new")).is_err());
        },
    );
}
