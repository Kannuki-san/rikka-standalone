use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ade_git::{Blob, Difference, Repo, Shadow};

use crate::support::{commit, git, repository, write};

struct Watched {
    store: tempfile::TempDir,
    shadow: Shadow,
}

fn watched(root: &Path, repo: Option<&Repo>) -> Watched {
    let store = tempfile::tempdir().expect("a temporary folder");
    let shadow = Shadow::open(root, repo, store.path()).expect("the folder is remembered");
    Watched { store, shadow }
}

impl Watched {
    fn paths(&mut self) -> Vec<PathBuf> {
        self.observe()
            .into_iter()
            .map(|difference| difference.path)
            .collect()
    }

    fn observe(&mut self) -> Vec<Difference> {
        self.shadow.observe().expect("the folder is read")
    }

    fn text(&self, blob: Option<&Blob>) -> Option<String> {
        let blob = blob?;
        let mut contents = self.shadow.contents([blob]).expect("contents are kept");
        let bytes = contents.remove(blob.oid()).expect("the blob was asked for");
        Some(String::from_utf8(bytes).expect("the files hold text"))
    }
}

#[test]
fn every_kind_of_change_is_seen_once_and_leaves_the_repository_alone() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    write(root, "moved.txt", "one\ntwo\nthree\nfour\n");
    write(root, "gone.sh", "exit\n");
    std::fs::set_permissions(root.join("gone.sh"), std::fs::Permissions::from_mode(0o755))
        .expect("it becomes executable");
    let index = std::fs::read(root.join(".git/index")).expect("the index");
    let mut watched = watched(root, Some(&repo));

    write(root, "src/main.rs", "fn main() {}\n");
    write(root, "new.txt", "fresh\n");
    write(root, "target/out", "ignored\n");
    std::fs::rename(root.join("moved.txt"), root.join("there.txt")).expect("moved");
    std::fs::remove_file(root.join("gone.sh")).expect("removed");

    let seen = watched.observe();
    let of = |path: &str| {
        seen.iter()
            .find(|difference| difference.path == Path::new(path))
            .unwrap_or_else(|| panic!("{path} is missing from {seen:?}"))
    };
    assert_eq!(seen.len(), 4, "{seen:?}");
    let edited = of("src/main.rs");
    assert_eq!(
        watched.text(edited.before.as_ref()).as_deref(),
        Some("fn main() {\n    let one = 1;\n}\n")
    );
    assert_eq!(
        watched.text(edited.after.as_ref()).as_deref(),
        Some("fn main() {}\n")
    );
    assert!(of("new.txt").before.is_none());
    assert_eq!(
        of("there.txt").from.as_deref(),
        Some(Path::new("moved.txt"))
    );
    let gone = of("gone.sh");
    assert!(gone.after.is_none());
    assert!(gone.before.as_ref().is_some_and(Blob::is_executable));

    assert!(watched.observe().is_empty(), "nothing changed since");
    assert_eq!(
        std::fs::read(root.join(".git/index")).expect("the index"),
        index
    );
}

#[test]
fn plain_folder_is_remembered_too() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    if git(folder.path(), &["--version"]).is_none() {
        return;
    }
    write(folder.path(), "a.txt", "one\n");
    let mut watched = watched(folder.path(), None);

    write(folder.path(), "a.txt", "two\n");

    assert_eq!(watched.paths(), [PathBuf::from("a.txt")]);
    assert!(!folder.path().join(".git").exists());
}

#[test]
fn a_reopened_store_starts_from_the_folder_as_it_is() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    let first = watched(root, Some(&repo));
    let mut beside = Shadow::open(root, Some(&repo), first.store.path())
        .expect("another process has a store of its own");
    write(root, "a.txt", "one\n");
    assert_eq!(beside.observe().expect("read").len(), 1);
    drop(first.shadow);

    write(root, "a.txt", "two\n");
    let mut reopened =
        Shadow::open(root, Some(&repo), first.store.path()).expect("the store reopens");
    assert!(reopened.observe().expect("read").is_empty());
    write(root, "a.txt", "three\n");
    assert_eq!(reopened.observe().expect("read").len(), 1);
}

#[test]
fn what_git_brings_from_commits_is_no_change() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    let run = |args: &[&str]| git(root, args).unwrap_or_else(|| panic!("git {args:?} failed"));
    commit(root, "both.txt", "base\n", "base").expect("committed");
    run(&["switch", "--quiet", "-c", "theirs"]);
    write(root, "brought.txt", "theirs\n");
    commit(root, "both.txt", "theirs\n", "theirs").expect("committed");
    let mut watched = watched(root, Some(&repo));

    run(&["switch", "--quiet", "main"]);
    assert!(watched.paths().is_empty(), "a checkout brought it all");

    write(root, "own.txt", "own\n");
    commit(root, "src/main.rs", "fn own() {}\n", "own").expect("committed");
    assert_eq!(
        watched.paths(),
        [PathBuf::from("own.txt"), PathBuf::from("src/main.rs")],
        "committing does not hide what was written"
    );

    run(&["merge", "--quiet", "--no-edit", "theirs"]);
    assert!(watched.paths().is_empty(), "a merge brought it all");

    run(&["reset", "--quiet", "--hard", "HEAD^"]);
    assert!(watched.paths().is_empty());
    commit(root, "both.txt", "ours\n", "ours").expect("committed");
    let _own = watched.observe();
    assert!(git(root, &["merge", "--quiet", "theirs"]).is_none());
    assert_eq!(
        watched.paths(),
        [PathBuf::from("both.txt")],
        "only the conflict is left to see"
    );

    write(root, "own.txt", "dropped\n");
    run(&["add", "own.txt"]);
    let _edited = watched.observe();
    run(&["restore", "--staged", "--worktree", "own.txt"]);
    assert_eq!(
        watched.paths(),
        [PathBuf::from("own.txt")],
        "throwing work away is a change"
    );
}

#[test]
fn contents_are_kept_as_they_are_on_disk() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    write(root, ".gitattributes", "*.txt text eol=crlf\n");
    commit(root, "dos.txt", "one\r\ntwo\r\n", "dos").expect("committed");
    let mut watched = watched(root, Some(&repo));

    write(root, "dos.txt", "one\r\nthree\r\n");

    let seen = watched.observe();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(
        watched.text(seen[0].before.as_ref()).as_deref(),
        Some("one\r\ntwo\r\n")
    );
    assert_eq!(
        watched.text(seen[0].after.as_ref()).as_deref(),
        Some("one\r\nthree\r\n")
    );
}

#[test]
fn large_and_unreadable_files_are_left_out() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    let mut watched = watched(root, Some(&repo));

    write(root, "large.bin", &"x".repeat(5 * 1024 * 1024));
    write(root, "nested/inner.txt", "inner\n");
    git(&root.join("nested"), &["init", "--quiet"]).expect("a nested repository");
    commit(&root.join("nested"), "inner.txt", "inner\n", "inner");
    write(root, "small.txt", "small\n");

    assert_eq!(watched.paths(), [PathBuf::from("small.txt")]);
}

#[test]
fn a_conflict_under_way_does_not_stop_the_watch() {
    let Some((folder, repo)) = repository() else {
        return;
    };
    let root = folder.path();
    commit(root, "both.txt", "base\n", "base").expect("committed");
    git(root, &["switch", "--quiet", "-c", "theirs"]).expect("switched");
    commit(root, "both.txt", "theirs\n", "theirs").expect("committed");
    git(root, &["switch", "--quiet", "main"]).expect("switched");
    commit(root, "both.txt", "ours\n", "ours").expect("committed");
    assert!(git(root, &["merge", "--quiet", "theirs"]).is_none());
    write(root, "both.txt", "theirs\n");

    let mut watched = watched(root, Some(&repo));
    write(root, "both.txt", "resolved\n");

    assert_eq!(watched.paths(), [PathBuf::from("both.txt")]);
}
