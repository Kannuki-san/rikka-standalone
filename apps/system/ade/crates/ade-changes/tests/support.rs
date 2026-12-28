use std::path::Path;
use std::process::Command;

pub(crate) fn repository() -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let root = folder.path();
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    git(root, &["config", "user.name", "ADE"]);
    git(root, &["config", "user.email", "ade@example.invalid"]);
    write(root, ".gitignore", "ignored/\n");
    write(root, "a.txt", "one\n");
    write(root, "b.txt", "one\n");
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "first"]);
    folder
}

pub(crate) fn git(root: &Path, args: &[&str]) {
    let ran = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("git runs");
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
}

pub(crate) fn write(root: &Path, path: &str, content: &str) {
    let at = root.join(path);
    if let Some(folder) = at.parent() {
        std::fs::create_dir_all(folder).expect("a folder to write into");
    }
    std::fs::write(at, content).expect("a file to write");
}

pub(crate) fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).expect("a file to read")
}
