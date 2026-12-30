use std::process::Command;

use rikka_backup::Configured;
use rikka_nix::Module;
use settings_backup::{Identity, Published, Repository};

fn has_git() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn modules(layout: &str) -> Vec<Configured> {
    vec![
        Configured {
            module: Module::Packages,
            text: "{ pkgs, ... }:\n{ }\n".to_owned(),
        },
        Configured {
            module: Module::Settings,
            text: format!(
                "{{ ... }}:\n{{\n  rikka.settings.\"rikka.windows\".layout = \"{layout}\";\n}}\n"
            ),
        },
    ]
}

fn git(args: &[&str]) {
    let status = Command::new("git").args(args).status().unwrap();
    assert!(status.success(), "git {args:?}");
}

fn identity() -> Identity {
    Identity {
        name: "Rikka".to_owned(),
        email: "rikka@example.com".to_owned(),
    }
}

#[test]
fn publishes_again_what_the_first_push_did_not_deliver() {
    if !has_git() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let remote = folder.path().join("configuration.git");
    let url = remote.to_str().unwrap();
    git(&["init", "--quiet", "--bare", "--initial-branch=main", url]);
    git(&["-C", url, "config", "receive.maxInputSize", "1"]);
    let laptop = Repository::new(folder.path().join("clone"));
    laptop
        .publish(url, &modules("tiling"), "laptop", &identity())
        .unwrap_err();

    git(&["-C", url, "config", "--unset", "receive.maxInputSize"]);
    assert_eq!(
        laptop
            .publish(url, &modules("tiling"), "laptop", &identity())
            .unwrap(),
        Published::Pushed
    );
    let fetched = Repository::fetch(url, &folder.path().join("checkout")).unwrap();
    assert_eq!(fetched, modules("tiling"));
}

#[test]
fn publishes_the_configuration_from_every_computer_onto_one_branch() {
    if !has_git() {
        return;
    }
    let remote_folder = tempfile::tempdir().unwrap();
    let remote = remote_folder.path().join("configuration.git");
    let url = remote.to_str().unwrap();
    git(&["init", "--quiet", "--bare", "--initial-branch=main", url]);
    let identity = identity();

    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let laptop = Repository::new(first.path().join("clone"));
    let desktop = Repository::new(second.path().join("clone"));
    assert_eq!(
        laptop
            .publish(url, &modules("tiling"), "laptop", &identity)
            .unwrap(),
        Published::Pushed
    );
    assert_eq!(
        laptop
            .publish(url, &modules("tiling"), "laptop", &identity)
            .unwrap(),
        Published::Unchanged
    );
    assert_eq!(
        desktop
            .publish(url, &modules("floating"), "desktop", &identity)
            .unwrap(),
        Published::Pushed
    );

    let checkout = tempfile::tempdir().unwrap();
    let fetched = Repository::fetch(url, &checkout.path().join("checkout")).unwrap();
    assert_eq!(fetched, modules("floating"));
}
