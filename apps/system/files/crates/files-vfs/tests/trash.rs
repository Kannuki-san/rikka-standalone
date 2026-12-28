use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use files_core::{Location, SCHEME_TRASH};
use files_vfs::{Change, Error, ListOptions, Task};
use rikka_file_operations::Store;
use rustix::thread::{CapabilitySet, CapabilitySets, set_capabilities};

use crate::support::{Sandbox, read, vfs};

fn sandbox_with_trash(name: &str) -> Sandbox {
    let sandbox = Sandbox::new(name);
    unsafe { std::env::set_var("XDG_DATA_HOME", sandbox.dir("data")) };
    sandbox
}

fn obey_file_permissions_even_as_root() {
    let none = CapabilitySets {
        effective: CapabilitySet::empty(),
        permitted: CapabilitySet::empty(),
        inheritable: CapabilitySet::empty(),
    };
    set_capabilities(None, none).expect("capabilities are dropped");
}

#[test]
fn trash_scheme_reaches_only_trashed_items() {
    let sandbox = sandbox_with_trash("trash-outside");
    sandbox.file("kept/inside.txt", b"kept");
    let outside = Location::from_scheme_and_path(SCHEME_TRASH, sandbox.0.join("kept"));
    let vfs = vfs();

    assert!(matches!(vfs.stat(&outside), Err(Error::NotFound { .. })));
    assert!(vfs.list(&outside, ListOptions::default()).is_err());
    assert!(vfs.read(&outside.child("inside.txt")).is_err());
    let outcome = rikka_file_operations::run(
        vfs,
        Task::Delete {
            items: vec![outside],
        },
    )
    .wait();

    assert!(!outcome.failures.is_empty());
    assert_eq!(read(&sandbox.0.join("kept/inside.txt")), b"kept");
}

#[test]
fn emptying_erases_everything_the_trash_holds() {
    obey_file_permissions_even_as_root();
    let sandbox = sandbox_with_trash("trash-emptied");
    sandbox.file("project/locked/deep/notes.txt", b"inner");
    sandbox.file("notes.txt", b"outer");
    for folder in ["project/locked/deep", "project/locked"] {
        std::fs::set_permissions(
            sandbox.0.join(folder),
            std::fs::Permissions::from_mode(0o555),
        )
        .expect("the folder is made read-only");
    }
    let vfs = vfs();
    vfs.trash(&sandbox.at("project")).expect("folder trashed");
    vfs.trash(&sandbox.at("notes.txt")).expect("file trashed");
    let stray = sandbox.file("data/Trash/files/stray.txt", b"no record");

    let items: Vec<Location> = vfs
        .walk(&Location::root_of(SCHEME_TRASH))
        .expect("the trash lists")
        .into_iter()
        .map(|entry| entry.location)
        .collect();
    assert!(items.contains(&Location::from_scheme_and_path(SCHEME_TRASH, stray)));
    let outcome = rikka_file_operations::run(vfs, Task::Delete { items }).wait();

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    for folder in ["data/Trash/files", "data/Trash/info"] {
        let left = std::fs::read_dir(sandbox.0.join(folder)).expect("the folder stays");
        assert_eq!(left.count(), 0, "{folder}");
    }
}

#[test]
fn watched_trash_reports_the_first_arrival() {
    let sandbox = sandbox_with_trash("trash-watched");
    sandbox.file("notes.txt", b"outer");
    let vfs = vfs();
    let root = Location::root_of(SCHEME_TRASH);
    let (sender, changes) = mpsc::channel();
    let _watch = vfs
        .watch(
            &root,
            Arc::new(move |change| {
                sender.send(change).ok();
            }),
        )
        .expect("the trash is watched");

    let change = || changes.recv_timeout(Duration::from_secs(30));
    let relisted = Ok(Change::Listing { at: root });
    assert_eq!(change(), relisted, "once the watch stands");
    vfs.trash(&sandbox.at("notes.txt")).expect("file trashed");
    assert_eq!(change(), relisted, "once the item arrives");
}

#[test]
fn deleting_trashed_folder_keeps_namesake() {
    let sandbox = sandbox_with_trash("trash-namesake");
    sandbox.file("project/notes.txt", b"inner");
    sandbox.file("notes.txt", b"outer");
    let vfs = vfs();
    let folder = vfs.trash(&sandbox.at("project")).expect("folder trashed");
    let namesake = vfs.trash(&sandbox.at("notes.txt")).expect("file trashed");

    assert!(matches!(vfs.delete(&folder), Err(Error::NotEmpty { .. })));
    let outcome = rikka_file_operations::run(
        Arc::clone(&vfs),
        Task::Delete {
            items: vec![folder.clone()],
        },
    )
    .wait();

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert!(vfs.stat(&folder).is_err());
    let listed = vfs
        .list(&Location::root_of(SCHEME_TRASH), ListOptions::default())
        .expect("the trash lists");
    assert!(listed.iter().any(|entry| entry.location == namesake));
    assert_eq!(
        vfs.restore(&namesake).expect("it comes back"),
        sandbox.at("notes.txt")
    );
}
