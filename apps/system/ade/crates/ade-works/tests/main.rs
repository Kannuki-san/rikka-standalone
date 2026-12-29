use std::fs;
use std::path::Path;

use ade_works::{SHADERS, WorkingFile, Works};

fn works(folder: &Path) -> Works {
    Works::new(folder.join("works"))
}

fn planned(works: &Works) -> WorkingFile {
    WorkingFile::planned(works, "hero", "psd", |_| false)
}

fn put(file: &mut WorkingFile, works: &Works, content: &str) -> Option<String> {
    file.write(works, |path| {
        rikka_fs::replace(path, content).map_err(|error| error.to_string())
    })
}

#[test]
fn version_control_leaves_the_folder_alone_whatever_made_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let works = works(folder.path());
    fs::create_dir_all(works.folder().join(SHADERS)).expect("made by something else");
    works.place("found").expect("a place");
    let ignore = works.folder().join(".gitignore");
    assert_eq!(fs::read_to_string(ignore).expect("it is there"), "*\n");
    assert_eq!(works.files().expect("listed"), [] as [&Path; 0]);
}

#[test]
fn two_documents_never_share_a_file() {
    let folder = tempfile::tempdir().expect("a folder");
    let works = works(folder.path());
    let (mut mine, mut other) = (planned(&works), planned(&works));
    assert_eq!(mine.path(), other.path(), "both plan the same name");

    assert_eq!(put(&mut mine, &works, "mine"), None);
    assert!(other.changed().is_none(), "a planned name is no file yet");
    let told = put(&mut other, &works, "other").expect("the name was taken");
    assert!(told.contains("hero 2.psd"), "{told}");
    assert_eq!(fs::read_to_string(mine.path()).expect("mine"), "mine");
    assert_eq!(fs::read_to_string(other.path()).expect("other"), "other");
}

#[test]
fn a_file_that_cannot_be_written_stays_unwritten_until_it_is() {
    let folder = tempfile::tempdir().expect("a folder");
    let works = works(folder.path());
    let mut file = planned(&works);
    let told = file.write(&works, |_| Err("the disk is full".to_owned()));
    assert!(told.is_some_and(|told| told.contains("the disk is full")));
    assert_eq!(file.unwritten(), Some("the disk is full"));
    assert!(!file.path().exists(), "no empty file is left");

    assert_eq!(put(&mut file, &works, "held"), None);
    assert_eq!(file.unwritten(), None);
    assert!(file.changed().is_none());
    rikka_fs::replace(file.path(), "by hand").expect("changed by another");
    let now = file.changed().expect("it is noticed");
    file.read_again(now);
    assert!(file.changed().is_none());
}
