use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use ade_changes::{ChangeSet, Standing, Tracking, apart_from_commands};
use rikka_file_edit::{History, Hunk};

use crate::support::{git, read, repository, write};

fn awaited(root: &Path, command: &str) -> Tracking {
    Tracking::begin(root, command, Standing::Awaited, None)
}

fn told(changes: Option<ChangeSet>) -> ChangeSet {
    changes.expect("the folder can be read")
}

fn counts(changes: &ChangeSet) -> Vec<(&str, usize, usize)> {
    changes
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.added, file.removed))
        .collect()
}

#[test]
fn command_is_told_what_it_changed() {
    let folder = repository();
    let root = folder.path();

    let tracking = awaited(root, "a script");
    write(root, "a.txt", "one\ntwo\n");
    write(root, "sub/new.txt", "new\n");
    write(root, "ignored/out", "built\n");
    std::fs::rename(root.join("b.txt"), root.join("c.txt")).expect("moved");
    let changes = told(tracking.finish());

    assert_eq!(
        counts(&changes),
        [("a.txt", 1, 0), ("c.txt", 0, 0), ("sub/new.txt", 1, 0)]
    );
    assert_eq!(changes.files[1].from.as_deref(), Some("b.txt"));
    assert_eq!((changes.added(), changes.removed()), (2, 0));

    write(root, "a.txt", "between two commands\n");
    assert!(told(awaited(root, "true").finish()).is_empty());
}

#[test]
fn overlapping_commands_never_share_a_change() {
    let folder = repository();
    let root = folder.path();

    let first = awaited(root, "sed -i s/one/two/ a.txt");
    let second = awaited(root, "sed -i s/one/two/ b.txt");
    let server = Tracking::begin(root, "serve", Standing::Background, None);
    write(root, "a.txt", "two\n");
    write(root, "b.txt", "two\n");
    write(root, "neither.txt", "made\n");

    assert_eq!(
        counts(&told(second.finish())),
        [("b.txt", 1, 1), ("neither.txt", 1, 0)]
    );
    assert_eq!(counts(&told(first.finish())), [("a.txt", 1, 1)]);
    write(root, "log.txt", "served\n");
    assert_eq!(counts(&told(server.finish())), [("log.txt", 1, 0)]);
}

#[test]
fn own_writes_during_a_command_are_not_its_work() {
    let folder = repository();
    let root = folder.path();

    let tracking = awaited(root, "cat > a.txt");
    write(root, "a.txt", "one\nby the command\n");
    apart_from_commands(&root.join("a.txt"), || {
        write(root, "a.txt", "written over\n");
    });
    let changes = told(tracking.finish());

    assert_eq!(counts(&changes), [("a.txt", 1, 0)]);
}

#[test]
fn commands_reach_the_other_checkouts_they_name() {
    let folder = repository();
    let root = folder.path().canonicalize().expect("the folder is there");
    git(&root, &["worktree", "add", "--quiet", "ignored/side"]);
    git(&root, &["worktree", "add", "--quiet", "ignored/side-two"]);
    let command = format!("cd {}/ignored/side && ./edit", root.display());

    let tracking = awaited(&root, &command);
    write(&root, "ignored/side/a.txt", "two\n");
    write(&root, "ignored/side-two/a.txt", "two\n");

    assert_eq!(
        counts(&told(tracking.finish())),
        [("ignored/side/a.txt", 1, 1)]
    );
}

#[test]
fn only_awaited_changes_are_put_back() {
    let folder = repository();
    let root = folder.path();
    let kept = tempfile::tempdir().expect("a temporary folder");
    let history = History::open(kept.path());
    history.set_checkpoint(10);

    let tracking = Tracking::begin(root, "work", Standing::Awaited, Some(&history));
    write(root, "a.txt", "two\n");
    std::fs::rename(root.join("b.txt"), root.join("c.txt")).expect("moved");
    let until_now = told(tracking.send_to_background());
    assert_eq!(until_now.files.len(), 2);
    write(root, "later.txt", "later\n");
    assert_eq!(told(tracking.finish()).files.len(), 3);

    history.rewind(10).expect("the history reads");
    assert_eq!(read(root, "a.txt"), "one\n");
    assert_eq!(read(root, "b.txt"), "one\n");
    assert!(!root.join("c.txt").exists());
    assert_eq!(read(root, "later.txt"), "later\n");
}

#[test]
fn many_files_are_counted_past_the_ones_listed() {
    let folder = repository();
    let root = folder.path();

    let tracking = awaited(root, "generate");
    for nth in 0..150 {
        write(root, &format!("made/{nth}.txt"), "one\ntwo\n");
    }
    let changes = told(tracking.finish());

    assert_eq!(changes.files.len() + changes.unlisted.files, 150);
    assert!(!changes.unlisted.is_empty());
    assert_eq!(changes.added(), 300);
}

#[test]
fn one_file_stays_one_change_across_looks() {
    let folder = repository();
    let root = folder.path();

    let tracking = awaited(root, "write and allow");
    write(root, "tool.sh", "one\n");
    let _until_now = told(tracking.send_to_background());
    std::fs::set_permissions(root.join("tool.sh"), std::fs::Permissions::from_mode(0o755))
        .expect("it becomes executable");
    let _until_now = told(tracking.send_to_background());
    write(root, "tool.sh", "one\ntwo\n");
    write(root, "gone.txt", "gone\n");
    let _until_now = told(tracking.send_to_background());
    std::fs::remove_file(root.join("gone.txt")).expect("removed");

    assert_eq!(counts(&told(tracking.finish())), [("tool.sh", 2, 0)]);
}

#[test]
fn enormous_lines_are_cut() {
    let folder = repository();
    let root = folder.path();

    let tracking = awaited(root, "bundle");
    write(root, "bundle.js", &"x".repeat(3 * 1024 * 1024));
    let changes = told(tracking.finish());

    assert_eq!(counts(&changes), [("bundle.js", 1, 0)]);
    let shown: usize = changes.files[0].hunks.iter().map(Hunk::bytes).sum();
    assert!(shown < 4096, "{shown} bytes are kept");
}

#[test]
fn a_folder_that_vanished_is_followed_again_once_it_is_back() {
    let folder = repository();
    let root = folder.path().join("plain");
    git(folder.path(), &["worktree", "add", "--quiet", "plain"]);
    for _ in 0..4 {
        git(folder.path(), &["worktree", "remove", "--force", "plain"]);
        assert!(awaited(&root, "work").finish().is_none());
        git(folder.path(), &["worktree", "prune"]);
        git(folder.path(), &["worktree", "add", "--quiet", "plain"]);
    }

    let tracking = awaited(&root, "work");
    write(&root, "a.txt", "two\n");
    assert_eq!(counts(&told(tracking.finish())), [("a.txt", 1, 1)]);
}
