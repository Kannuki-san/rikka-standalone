use nix_sources::{Library, StagedSources};
use rikka_nix::{Caches, Flake, FlakeKind, FlakeRef, LockedRef, Source, Sources};

const CACHE: &str = "https://a.cachix.org";

fn source(name: &str) -> Source {
    Source {
        flake: Some(Flake::new(
            FlakeKind::Plain,
            FlakeRef::parse(&format!("github:a/{name}")).unwrap(),
            LockedRef::parse(&format!("github:a/{name}/1?narHash=sha256-a")).unwrap(),
        )),
        caches: Caches::from([(CACHE.to_owned(), ["a-1:key".to_owned()].into())]),
    }
}

fn names(library: &Library) -> Vec<&str> {
    library.known().keys().map(String::as_str).collect()
}

#[test]
fn added_repositories_outlive_the_window_and_damage() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("deep/sources.json");
    let mut sources = StagedSources::default();
    sources.know("b", source("b"));

    let mut library = Library::open(&file);
    assert!(library.follow(&sources, 7));
    library.save().expect("it saves");
    assert!(!library.follow(&sources, 9), "nothing changed since");
    let again = Library::open(&file);
    assert_eq!(again.known(), library.known());
    assert_eq!(again.known()["b"].source(), source("b"));
    assert_eq!(again.known()["b"].checked, 7);

    std::fs::write(&file, "{ damaged").unwrap();
    assert!(Library::open(&file).known().is_empty());
    let kept = std::fs::read_to_string(file.with_file_name("sources.json.unreadable"));
    assert_eq!(kept.expect("the damaged file is kept"), "{ damaged");
}

#[test]
fn waiting_changes_to_what_the_system_uses_are_remembered_once_applied() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut library = Library::open(folder.path().join("sources.json"));
    let mut used = source("used");
    used.flake.as_mut().unwrap().packages.insert("x".to_owned());
    let mut sources = StagedSources::default();
    sources.rebase([("used".to_owned(), used)].into_iter().collect());
    sources.know("idle", source("idle"));
    library.follow(&sources, 1);
    assert_eq!(names(&library), ["idle", "used"], "both come along");

    sources.trust_cache("used", CACHE, None);
    sources.trust_cache("idle", CACHE, None);
    library.follow(&sources, 1);
    assert_eq!(library.known()["used"].trusted.len(), 1);
    assert!(library.known()["idle"].trusted.is_empty());

    sources.remove("used");
    sources.remove("idle");
    library.follow(&sources, 1);
    assert_eq!(names(&library), ["used"], "it can still be taken back");
    sources.rebase(Sources::default());
    library.follow(&sources, 1);
    assert!(library.known().is_empty());
}
