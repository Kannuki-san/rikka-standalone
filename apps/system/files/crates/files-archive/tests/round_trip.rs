use std::path::PathBuf;
use std::sync::Arc;

use files_archive::{ArchiveBackend, Format, Level, Packing};
use files_core::Location;
use files_vfs::{Backend, ListOptions, Operation};
use rikka_file_operations::Store;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("files-archive-{name}"));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).expect("create directory");
        Self(path)
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent directory"))
            .expect("create parent directories");
        std::fs::write(path, contents).expect("write file");
    }

    fn at(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn finished(job: &Operation) {
    let outcome = job.wait();
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert!(!outcome.cancelled);
}

fn backend() -> ArchiveBackend {
    ArchiveBackend::new(Arc::new(rikka_mime::Database::load()))
}

fn names(entries: &[files_core::Entry]) -> Vec<&str> {
    let mut names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    names.sort_unstable();
    names
}

fn read(backend: &ArchiveBackend, at: &Location) -> String {
    let mut reader = backend.read(at).expect("open entry");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut reader, &mut text).expect("read entry");
    text
}

fn packing(sandbox: &Sandbox, sources: &[&str], password: Option<&str>) -> Packing {
    Packing {
        sources: sources.iter().map(|source| sandbox.at(source)).collect(),
        into: sandbox.at("out.zip"),
        format: Format::Zip,
        level: Level::Balanced,
        password: password.map(str::to_owned),
    }
}

#[test]
fn packing_over_an_archive_leaves_it_alone() {
    let sandbox = Sandbox::new("occupied");
    sandbox.write("photos/a.txt", "hello");
    sandbox.write("out.zip", "an earlier archive");

    let outcome = files_archive::compress(packing(&sandbox, &["photos"], None)).wait();
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(
        std::fs::read_to_string(sandbox.at("out.zip")).expect("the earlier archive stays"),
        "an earlier archive"
    );
}

#[test]
fn unpacking_beside_the_same_folder_changes_nothing_in_it() {
    let sandbox = Sandbox::new("beside");
    sandbox.write("photos/a.txt", "packed");
    finished(&files_archive::compress(packing(
        &sandbox,
        &["photos"],
        None,
    )));
    sandbox.write("photos/a.txt", "edited since");

    let unpacking = files_archive::extract(sandbox.at("out.zip"), sandbox.0.clone(), None);
    finished(&unpacking);

    let read = |relative: &str| std::fs::read_to_string(sandbox.at(relative)).expect("read file");
    assert_eq!(read("photos/a.txt"), "edited since");
    assert_eq!(read("out/photos/a.txt"), "packed");
}

#[test]
fn unpacking_with_the_password_after_a_refusal_leaves_one_folder() {
    let sandbox = Sandbox::new("locked");
    sandbox.write("a.txt", "one");
    sandbox.write("b.txt", "two");
    let locked = packing(&sandbox, &["a.txt", "b.txt"], Some("secret"));
    finished(&files_archive::compress(locked));
    let extract = |password: Option<&str>| {
        let password = password.map(str::to_owned);
        files_archive::extract(sandbox.at("out.zip"), sandbox.0.clone(), password)
    };

    assert_eq!(extract(None).wait().failures.len(), 1);
    assert!(
        !sandbox.at("out").exists(),
        "a refused archive leaves nothing"
    );
    finished(&extract(Some("secret")));
    assert_eq!(
        std::fs::read_to_string(sandbox.at("out/a.txt")).expect("read extracted file"),
        "one"
    );
}

#[test]
fn packed_folder_round_trips() {
    let sandbox = Sandbox::new("round-trip");
    sandbox.write("photos/a.txt", "hello");
    sandbox.write("photos/2026/b.txt", "world");
    let archive = sandbox.at("out.zip");

    let packing = files_archive::compress(Packing {
        sources: vec![sandbox.at("photos")],
        into: archive.clone(),
        format: Format::Zip,
        level: Level::Balanced,
        password: None,
    });
    finished(&packing);
    assert!(archive.is_file());

    let backend = backend();
    let root = backend
        .browse(&Location::from_path(&archive), None)
        .expect("open written archive");
    assert_eq!(root.name(), "out.zip");

    let top = backend
        .list(&root, ListOptions::default())
        .expect("list directory");
    assert_eq!(names(&top), ["photos"]);
    assert!(top[0].is_directory());

    let inside = root.child("photos");
    let listing = backend
        .list(&inside, ListOptions::default())
        .expect("list directory");
    assert_eq!(names(&listing), ["2026", "a.txt"]);
    assert_eq!(read(&backend, &inside.child("a.txt")), "hello");
    assert_eq!(
        read(&backend, &inside.child("2026").child("b.txt")),
        "world"
    );

    assert_eq!(
        backend.parent_of(&root),
        Some(Location::from_path(&sandbox.0))
    );

    let into = sandbox.at("restored");
    std::fs::create_dir_all(&into).expect("create target directory");
    let unpacking = files_archive::extract(archive, into.clone(), None);
    finished(&unpacking);

    assert_eq!(
        std::fs::read_to_string(into.join("photos/a.txt")).expect("read extracted file"),
        "hello"
    );
    assert_eq!(
        std::fs::read_to_string(into.join("photos/2026/b.txt")).expect("read extracted file"),
        "world"
    );
}
