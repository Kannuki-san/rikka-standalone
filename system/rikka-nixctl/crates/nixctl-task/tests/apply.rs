use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use nixctl_task::{Ending, Site, execute};
use rikka_nix::{Document, Module};
use rikka_nix_protocol::{Action, ChangeState, ModuleFile, Request};

use crate::support::{self, ACTIVATING, Heard, script};

const BEFORE: &str = "{ time.timeZone = \"Asia/Tokyo\"; }\n";
const AFTER: &str = "{ time.timeZone = \"Europe/Paris\"; }\n";

fn site(folder: &Path, configurations: &str) -> Site {
    let site = support::site(folder, configurations);
    std::fs::write(site.modules.join(Module::System.file_name()), BEFORE).expect("it writes");
    site
}

fn change(action: Action) -> Request {
    Request::Apply {
        files: vec![ModuleFile {
            module: Module::System,
            base: BEFORE.to_owned(),
            contents: AFTER.to_owned(),
        }],
        action,
    }
}

#[test]
fn failed_apply_restores_modules_only_before_activation() {
    let cases = [
        (Action::Switch, "building", ChangeState::Untouched, BEFORE),
        (Action::Switch, ACTIVATING, ChangeState::Modified, AFTER),
        (Action::Build, ACTIVATING, ChangeState::Untouched, BEFORE),
    ];
    for (action, says, expected, left) in cases {
        let folder = tempfile::tempdir().expect("it makes a folder");
        let site = site(folder.path(), "workstation");
        script(
            &site.programs,
            "nixos-rebuild",
            &format!("echo {says}\nexit 4"),
        );

        let ending = execute(change(action), &site, &mut Heard::default());

        let Ending::Failed { changes, .. } = ending else {
            panic!("{action:?} after `{says}` should fail");
        };
        assert_eq!(changes, expected, "{action:?} after `{says}`");
        assert_eq!(
            std::fs::read_to_string(site.modules.join(Module::System.file_name()))
                .expect("it reads"),
            left,
            "{action:?} after `{says}`"
        );
    }
}

#[test]
fn live_runs_drop_settings_of_apps_no_longer_offered() {
    let cases = [
        (Action::Switch, false),
        (Action::Test, false),
        (Action::Boot, true),
        (Action::Build, true),
    ];
    for (action, kept) in cases {
        let folder = tempfile::tempdir().expect("it makes a folder");
        let site = site(folder.path(), "workstation");
        script(&site.programs, "nixos-rebuild", "exit 0");
        let mut apps = Module::Apps.blank();
        apps.set("rikka.apps.browser.enable", true)
            .expect("it sets");
        apps.set("rikka.apps.retired.enable", true)
            .expect("it sets");
        let apps_file = site.modules.join(Module::Apps.file_name());
        std::fs::write(&apps_file, apps.source()).expect("it writes");

        let ending = execute(change(action), &site, &mut Heard::default());

        assert!(
            matches!(ending, Ending::Done { .. }),
            "{action:?}: {ending:?}"
        );
        let left = Document::parse(std::fs::read_to_string(&apps_file).expect("it reads"))
            .expect("it parses");
        assert_eq!(
            left.get::<bool>("rikka.apps.browser.enable"),
            Ok(Some(true)),
            "{action:?}"
        );
        assert_eq!(
            left.get::<bool>("rikka.apps.retired.enable"),
            Ok(kept.then_some(true)),
            "{action:?}"
        );
    }
}

#[test]
fn failing_to_drop_settings_keeps_the_run_done() {
    let folder = tempfile::tempdir().expect("it makes a folder");
    let site = site(folder.path(), "workstation");
    script(&site.programs, "nixos-rebuild", "exit 0");
    std::fs::remove_file(&site.catalog).expect("it removes the catalog");
    let mut heard = Heard::default();

    let ending = execute(change(Action::Switch), &site, &mut heard);

    assert!(matches!(ending, Ending::Done { .. }), "{ending:?}");
    assert!(
        heard
            .lines
            .iter()
            .any(|line| line.starts_with("failed to remove settings")),
        "{:?}",
        heard.lines
    );
}

#[test]
fn new_modules_are_shown_to_nix_in_a_git_repository_until_the_apply_fails() {
    for (tracked, status) in [(true, 0), (false, 0), (true, 4)] {
        let folder = tempfile::tempdir().expect("it makes a folder");
        let site = site(folder.path(), "workstation");
        if tracked {
            std::fs::create_dir(folder.path().join(".git")).expect("it makes a repository");
        }
        script(&site.programs, "git", "echo \"git $@\"");
        script(&site.programs, "nixos-rebuild", &format!("exit {status}"));
        let mut heard = Heard::default();

        let ending = execute(change(Action::Switch), &site, &mut heard);

        assert_eq!(matches!(ending, Ending::Done { .. }), status == 0);
        let runs: Vec<&String> = heard
            .lines
            .iter()
            .filter(|line| line.starts_with("git "))
            .collect();
        let expected = match (tracked, status) {
            (false, _) => vec![],
            (true, 0) => vec![" add "],
            (true, _) => vec![" add ", " rm --cached "],
        };
        assert_eq!(runs.len(), expected.len(), "{runs:?}");
        for (run, verb) in runs.into_iter().zip(expected) {
            let names = |module: Module| run.contains(&format!("/{}", module.file_name()));
            assert!(run.contains(verb), "{run}");
            assert!(
                names(Module::SourceLoader) && names(Module::Sources),
                "{run}"
            );
            assert!(!names(Module::System), "it was there before: {run}");
        }
    }
}

#[test]
fn rebuild_lets_git_trust_the_owner_of_the_flake() {
    let folder = tempfile::tempdir().expect("it makes a folder");
    let site = site(folder.path(), "workstation");
    script(&site.programs, "nixos-rebuild", "echo \"$SUDO_UID\"");
    let mut heard = Heard::default();

    let ending = execute(change(Action::Switch), &site, &mut heard);

    assert!(matches!(ending, Ending::Done { .. }), "{ending:?}");
    let owner = std::fs::metadata(&site.flake).expect("it exists").uid();
    assert_eq!(heard.lines, [owner.to_string()]);
}

#[test]
fn rebuild_follows_the_flakes_only_configuration() {
    let cases = [
        ("renamed", Some("renamed")),
        ("one\\ntwo", None),
        ("", None),
    ];
    for (configurations, chosen) in cases {
        let folder = tempfile::tempdir().expect("it makes a folder");
        let site = site(folder.path(), configurations);
        script(&site.programs, "nixos-rebuild", "echo \"$@\"");
        let mut heard = Heard::default();

        let ending = execute(change(Action::Switch), &site, &mut heard);

        assert!(matches!(ending, Ending::Done { .. }), "{ending:?}");
        let flake = site.flake.display().to_string();
        let target = match chosen {
            Some(name) => format!("{flake}#{name}"),
            None => flake,
        };
        assert_eq!(
            heard.lines,
            [format!(
                "switch --flake {target} --no-reexec --log-format internal-json"
            )],
            "{configurations:?}"
        );
    }
}
