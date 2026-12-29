use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use ade_tools::{BASH, EDIT, SECRET, Sandbox, VIEW, WRITE};
use rikka_llm::json;
use tempfile::TempDir;

use crate::support::{Project, named};

const LAUNCHER: &str = "#!/bin/sh\nprintf '%s\\n' \"$@\"\n";

fn programs() -> TempDir {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let launcher = folder.path().join("bwrap");
    std::fs::write(&launcher, LAUNCHER).expect("launcher should be written");
    std::fs::set_permissions(&launcher, Permissions::from_mode(0o755))
        .expect("launcher should become executable");
    folder
}

fn sandboxed(programs: &Path) -> Project {
    Project::fitted(|setup| setup.sandboxed(Sandbox::with_programs(programs)))
}

#[tokio::test]
async fn commands_go_through_the_launcher_with_only_their_folder_writable() {
    let programs = programs();
    let project = sandboxed(programs.path());

    let reply = project
        .call(BASH, json!({ "command": "echo hello" }))
        .await
        .expect("call input should parse");
    let given: Vec<&str> = reply.text().lines().collect();

    for wall in ["--unshare-all", "--clearenv", "--new-session", "--seccomp"] {
        assert!(given.contains(&wall), "{given:?}");
    }
    let root = project
        .at("")
        .canonicalize()
        .expect("project should exist")
        .display()
        .to_string();
    let writable: Vec<&str> = given
        .windows(2)
        .filter(|pair| matches!(pair[0], "--bind" | "--bind-try" | "--dev-bind"))
        .map(|pair| pair[1])
        .collect();
    assert_eq!(writable, [root.as_str()]);
    let kept = format!("{root}/.rikka");
    assert!(
        given
            .windows(2)
            .any(|pair| pair == ["--ro-bind", kept.as_str()]),
        "{given:?}"
    );
    assert_eq!(given[given.len() - 2..], ["-lc", "echo hello"]);
}

#[tokio::test]
async fn file_tools_do_not_follow_a_link_out_of_the_folder() {
    let programs = programs();
    let project = sandboxed(programs.path());
    let outside = tempfile::tempdir().expect("temp dir should be created");
    let secret = outside.path().join("secret.png");
    std::fs::write(&secret, "private").expect("file should be written");
    symlink(&secret, project.at("link.png")).expect("link should be made");

    let absolute = secret.display().to_string();
    for path in ["link.png", absolute.as_str()] {
        for (tool, input) in [
            (VIEW, json!({ "path": path })),
            (WRITE, json!({ "path": path, "content": "changed" })),
            (
                EDIT,
                json!({ "path": path, "edits": [{ "old_string": "private", "new_string": "changed" }] }),
            ),
        ] {
            let reached = project
                .call(tool, input)
                .await
                .is_ok_and(|reply| !reply.is_failed());
            assert!(!reached, "{tool} reached {path}");
        }
    }
    assert_eq!(
        std::fs::read_to_string(&secret).expect("file should be readable"),
        "private"
    );
}

#[test]
fn a_sandboxed_conversation_asks_for_no_secrets() {
    let programs = programs();

    assert!(
        sandboxed(programs.path())
            .function(&named(SECRET))
            .is_none()
    );
    assert!(Project::open().function(&named(SECRET)).is_some());
}
