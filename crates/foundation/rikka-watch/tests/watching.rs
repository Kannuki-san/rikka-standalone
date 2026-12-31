use std::path::Path;

use rikka_watch::{Change, ChangeKind, Error, Event, Reach, Watches};

fn changes(watches: &mut Watches) -> Vec<(std::path::PathBuf, ChangeKind)> {
    watches
        .read()
        .unwrap()
        .into_iter()
        .map(|event| match event {
            Event::Changed(Change { path, kind }) => (path, kind),
            Event::Lost => panic!("events were lost"),
        })
        .collect()
}

fn saw(seen: &[(std::path::PathBuf, ChangeKind)], path: &Path, kind: ChangeKind) -> bool {
    seen.iter().any(|(at, what)| at == path && *what == kind)
}

#[test]
fn folder_reports_entries_and_contents_by_path() {
    let folder = tempfile::tempdir().unwrap();
    let mut watches = Watches::new().unwrap();
    watches.watch(folder.path(), Reach::Contents).unwrap();

    let note = folder.path().join("note.txt");
    std::fs::write(&note, "one").unwrap();
    let moved = folder.path().join("moved.txt");
    std::fs::rename(&note, &moved).unwrap();
    std::fs::remove_file(&moved).unwrap();

    let seen = changes(&mut watches);
    assert!(saw(&seen, &note, ChangeKind::Created), "{seen:?}");
    assert!(saw(&seen, &note, ChangeKind::Written), "{seen:?}");
    assert!(saw(&seen, &note, ChangeKind::Removed), "{seen:?}");
    assert!(saw(&seen, &moved, ChangeKind::Created), "{seen:?}");
    assert!(saw(&seen, &moved, ChangeKind::Removed), "{seen:?}");
    assert!(changes(&mut watches).is_empty());
}

#[test]
fn entries_reach_ignores_writes() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("kept.txt");
    std::fs::write(&file, "one").unwrap();
    let mut watches = Watches::new().unwrap();
    watches.watch(folder.path(), Reach::Entries).unwrap();

    std::fs::write(&file, "two").unwrap();

    assert!(changes(&mut watches).is_empty());
}

#[test]
fn tree_follows_folders_made_and_moved_after_watching() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let mut watches = Watches::new().unwrap();
    watches.watch(root.path(), Reach::Tree).unwrap();

    let album = root.path().join("album");
    std::fs::create_dir(&album).unwrap();
    std::fs::write(album.join("early.flac"), "x").unwrap();
    let seen = changes(&mut watches);
    assert!(saw(&seen, &album, ChangeKind::Created), "{seen:?}");
    assert!(
        saw(&seen, &album.join("early.flac"), ChangeKind::Created),
        "a file made before the new folder was watched is still reported: {seen:?}"
    );

    std::fs::write(album.join("late.flac"), "x").unwrap();
    let seen = changes(&mut watches);
    assert!(
        saw(&seen, &album.join("late.flac"), ChangeKind::Written),
        "{seen:?}"
    );

    let away = outside.path().join("album");
    std::fs::rename(&album, &away).unwrap();
    assert!(saw(&changes(&mut watches), &album, ChangeKind::Removed));
    std::fs::write(away.join("elsewhere.flac"), "x").unwrap();
    assert!(
        changes(&mut watches).is_empty(),
        "a folder moved out is no longer watched"
    );
}

#[test]
fn folder_made_again_is_followed_again() {
    let root = tempfile::tempdir().unwrap();
    let above = root.path().join("project");
    let folder = above.join("notes");
    std::fs::create_dir_all(&folder).unwrap();
    for reach in [Reach::Contents, Reach::Tree] {
        let mut watches = Watches::new().unwrap();
        watches.watch(&folder, reach).unwrap();

        std::fs::remove_dir_all(&above).unwrap();
        assert!(saw(&changes(&mut watches), &folder, ChangeKind::Removed));

        let early = folder.join("early.txt");
        std::fs::create_dir(&above).unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&early, "x").unwrap();
        let seen = changes(&mut watches);
        assert!(saw(&seen, &folder, ChangeKind::Created), "{seen:?}");
        assert!(saw(&seen, &early, ChangeKind::Created), "{seen:?}");

        let late = folder.join("late.txt");
        std::fs::write(&late, "x").unwrap();
        let seen = changes(&mut watches);
        assert!(saw(&seen, &late, ChangeKind::Written), "{seen:?}");
    }
}

#[test]
fn replaced_file_and_folder_moved_away_are_followed_by_path() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("kept.txt");
    let folder = root.path().join("folder");
    std::fs::write(&file, "one").unwrap();
    std::fs::create_dir(&folder).unwrap();
    let mut watches = Watches::new().unwrap();
    watches.watch(&file, Reach::Contents).unwrap();
    watches.watch(&folder, Reach::Contents).unwrap();

    let written = root.path().join("written.txt");
    std::fs::write(&written, "two").unwrap();
    std::fs::rename(&written, &file).unwrap();
    let away = root.path().join("away");
    std::fs::rename(&folder, &away).unwrap();
    let seen = changes(&mut watches);
    assert!(saw(&seen, &file, ChangeKind::Created), "{seen:?}");
    assert!(saw(&seen, &folder, ChangeKind::Removed), "{seen:?}");

    std::fs::write(away.join("elsewhere.txt"), "x").unwrap();
    assert!(changes(&mut watches).is_empty());
    std::fs::write(&file, "three").unwrap();
    std::fs::create_dir(&folder).unwrap();
    let seen = changes(&mut watches);
    assert!(saw(&seen, &file, ChangeKind::Written), "{seen:?}");
    assert!(saw(&seen, &folder, ChangeKind::Created), "{seen:?}");
}

#[test]
fn unwatched_folder_is_not_followed_when_made_again() {
    let root = tempfile::tempdir().unwrap();
    let (left, right) = (root.path().join("left"), root.path().join("right"));
    let mut watches = Watches::new().unwrap();
    watches.watch(root.path(), Reach::Contents).unwrap();
    for folder in [&left, &right] {
        std::fs::create_dir(folder).unwrap();
        watches.watch(folder, Reach::Contents).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
    changes(&mut watches);
    watches.unwatch(&left);
    watches.unwatch(root.path());
    changes(&mut watches);

    std::fs::create_dir(&left).unwrap();
    std::fs::create_dir(&right).unwrap();
    let seen = changes(&mut watches);
    assert_eq!(seen, [(right, ChangeKind::Created)]);
}

#[test]
fn awaited_folder_is_watched_once_it_is_there() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("media").join("drive");
    let mut watches = Watches::new().unwrap();
    watches.await_path(&folder, Reach::Entries).unwrap();

    std::fs::create_dir_all(&folder).unwrap();
    changes(&mut watches);
    let photo = folder.join("photo.png");
    std::fs::write(&photo, "x").unwrap();

    assert_eq!(changes(&mut watches), [(photo, ChangeKind::Created)]);
}

#[test]
fn unwatch_stops_reports_and_missing_path_is_not_found() {
    let folder = tempfile::tempdir().unwrap();
    let mut watches = Watches::new().unwrap();
    watches.watch(folder.path(), Reach::Contents).unwrap();
    watches.unwatch(folder.path());
    std::fs::write(folder.path().join("quiet.txt"), "x").unwrap();
    assert!(changes(&mut watches).is_empty());

    assert!(matches!(
        watches.watch(&folder.path().join("missing"), Reach::Entries),
        Err(Error::NotFound(_))
    ));
}
