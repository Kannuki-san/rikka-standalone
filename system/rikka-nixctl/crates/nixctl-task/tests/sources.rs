use std::collections::BTreeMap;
use std::path::PathBuf;

use nixctl_task::{Ending, Site, execute};
use rikka_nix::{Document, Flake, FlakeKind, FlakeRef, LockedRef, Module, Source, Sources};
use rikka_nix_protocol::{Action, ChangeState, Request};

use crate::support::{Heard, script, site};

const CACHE: &str = "https://a.cachix.org";
const KEY: &str = "a.cachix.org-1:c2lnbmVk";

fn locked(name: &str, revision: &str) -> LockedRef {
    LockedRef::parse(&format!("github:owner/{name}/{revision}?narHash=sha256-a")).expect("a lock")
}

fn source(name: &str, held: bool) -> (String, Source) {
    let reference = FlakeRef::parse(&format!("github:owner/{name}")).expect("a reference");
    let flake = Flake {
        held,
        ..Flake::new(FlakeKind::Plain, reference, locked(name, "old"))
    };
    let source = Source {
        flake: Some(flake),
        caches: BTreeMap::new(),
    };
    (name.to_owned(), source)
}

fn file(site: &Site) -> PathBuf {
    site.modules.join(Module::Sources.file_name())
}

fn write(site: &Site, sources: &Sources) {
    let document = sources.document().expect("it renders");
    std::fs::write(file(site), document.source()).expect("it writes");
}

fn lock_of(site: &Site, name: &str) -> LockedRef {
    let text = std::fs::read_to_string(file(site)).expect("it reads");
    let document = Document::parse(text).expect("it parses");
    let sources = Sources::read(&document).expect("they read");
    let flake = sources.get(name).and_then(|source| source.flake.clone());
    flake.expect("the flake is there").locked
}

const NIX: &str = r#"case "$1 $2" in
  "flake update") echo locked > "$4/flake.lock" ;;
  "flake metadata")
    for argument; do
      case "$argument" in
        github:owner/gone) echo "error: not found" >&2; exit 1 ;;
        github:*) printf '{"url": "%s/new?narHash=sha256-b"}' "$argument" ;;
      esac
    done ;;
  *) printf workstation ;;
esac"#;

#[test]
fn update_moves_repositories_except_held_and_unreachable_ones() {
    for (status, moved) in [(0, true), (4, false)] {
        let folder = tempfile::tempdir().expect("it makes a folder");
        let site = site(folder.path(), "");
        script(&site.programs, "nix", NIX);
        script(&site.programs, "nixos-rebuild", &format!("exit {status}"));
        write(
            &site,
            &[
                source("followed", false),
                source("held", true),
                source("gone", false),
            ]
            .into_iter()
            .collect(),
        );
        let mut heard = Heard::default();

        let update = Request::Update {
            action: Action::Switch,
        };
        let ending = execute(update, &site, &mut heard);

        match (&ending, moved) {
            (Ending::Done { .. }, true) => {}
            (Ending::Failed { changes, .. }, false) => {
                assert_eq!(*changes, ChangeState::Untouched);
                assert!(!folder.path().join("flake.lock").exists());
            }
            _ => panic!("exit {status}: {ending:?}"),
        }
        let followed = match moved {
            true => LockedRef::parse("github:owner/followed/new?narHash=sha256-b").unwrap(),
            false => locked("followed", "old"),
        };
        assert_eq!(lock_of(&site, "followed"), followed);
        assert_eq!(lock_of(&site, "held"), locked("held", "old"));
        assert_eq!(lock_of(&site, "gone"), locked("gone", "old"));
        assert!(
            heard
                .lines
                .iter()
                .any(|line| line.starts_with("gone stays at its current revision")),
            "{:?}",
            heard.lines
        );
    }
}

#[test]
fn first_rebuild_already_trusts_the_caches_it_adds() {
    let folder = tempfile::tempdir().expect("it makes a folder");
    let site = site(folder.path(), "workstation");
    script(&site.programs, "nixos-rebuild", "echo \"$@\"");
    let (name, mut added) = source("a", false);
    added
        .caches
        .insert(CACHE.to_owned(), [KEY.to_owned()].into());
    let sources: Sources = [(name, added)].into_iter().collect();
    let document = sources.document().expect("it renders");
    let request = Request::Apply {
        files: vec![rikka_nix_protocol::ModuleFile {
            module: Module::Sources,
            base: Module::Sources.blank().source().to_owned(),
            contents: document.source().to_owned(),
        }],
        action: Action::Switch,
    };
    let mut heard = Heard::default();

    let ending = execute(request, &site, &mut heard);

    assert!(matches!(ending, Ending::Done { .. }), "{ending:?}");
    let expected =
        format!("--option extra-substituters {CACHE} --option extra-trusted-public-keys {KEY}");
    assert!(heard.lines[0].ends_with(&expected), "{:?}", heard.lines);
}
