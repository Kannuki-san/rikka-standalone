use nix_sources::{Affected, Feature, StagedSources};
use rikka_nix::{Caches, Flake, FlakeKind, FlakeRef, LockedRef, Source, Sources};

const CACHE: &str = "https://a.cachix.org";

fn locked(revision: &str) -> LockedRef {
    LockedRef::parse(&format!("github:a/b/{revision}?narHash=sha256-a")).unwrap()
}

fn caches() -> Caches {
    Caches::from([(CACHE.to_owned(), ["a-1:key".to_owned()].into())])
}

fn source(revision: &str) -> Source {
    Source {
        flake: Some(Flake::new(
            FlakeKind::Plain,
            FlakeRef::parse("github:a/b").unwrap(),
            locked(revision),
        )),
        caches: caches(),
    }
}

fn feature(module: &str, option: Option<&str>) -> Feature {
    Feature {
        module: module.to_owned(),
        option: option.map(str::to_owned),
        about: String::new(),
    }
}

fn with_package(revision: &str, package: &str) -> Source {
    let mut source = source(revision);
    if let Some(flake) = &mut source.flake {
        flake.packages.insert(package.to_owned());
    }
    source
}

fn system(sources: &[(&str, Source)]) -> Sources {
    sources
        .iter()
        .map(|(name, source)| ((*name).to_owned(), source.clone()))
        .collect()
}

#[test]
fn an_added_repository_reaches_the_system_only_once_used() {
    let mut staged = StagedSources::default();
    staged.know("games", source("1"));
    assert!(!staged.is_changed());
    assert!(staged.written().is_empty());
    assert!(!staged.is_used("games"));

    staged.include("games", "osu");
    assert!(staged.is_changed());
    assert_eq!(
        staged.written(),
        system(&[("games", with_package("1", "osu"))])
    );
    assert_eq!(
        staged.system_changes()[0].what,
        Affected::Cache {
            address: CACHE.to_owned(),
            keys: caches()[CACHE].clone(),
        },
        "using it trusts its cache, which is told"
    );

    staged.exclude("games", "osu");
    assert!(!staged.is_changed());
}

#[test]
fn features_keep_their_module_while_any_of_their_options_is_on() {
    let (one, two) = (
        feature("default", Some("programs.a.enable")),
        feature("default", Some("programs.b.enable")),
    );
    let laptop = feature("laptop", None);
    let mut staged = StagedSources::default();
    staged.know("games", source("1"));

    for feature in [&one, &two, &laptop] {
        staged.set_feature("games", feature, true);
        assert!(staged.has_feature("games", feature));
    }
    staged.set_feature("games", &one, false);
    assert!(!staged.has_feature("games", &one));
    assert!(staged.has_feature("games", &two));
    staged.set_feature("games", &two, false);
    let flake = staged.flake("games").unwrap();
    assert_eq!(flake.features.keys().collect::<Vec<_>>(), ["laptop"]);
    staged.set_feature("games", &laptop, false);
    assert!(!staged.is_changed());
}

#[test]
fn one_kernel_is_chosen_across_repositories() {
    let mut staged = StagedSources::default();
    staged.know("one", source("1"));
    staged.know("two", source("1"));

    staged.set_kernel("one", Some("linuxPackages-a".to_owned()));
    staged.set_kernel("two", Some("linuxPackages-b".to_owned()));

    assert_eq!(staged.flake("one").unwrap().kernel, None);
    assert_eq!(staged.written().iter().count(), 1);
    staged.set_kernel("two", None);
    assert!(!staged.is_changed());
}

#[test]
fn taking_a_removal_back_never_leaves_two_kernels() {
    let with_kernel = |kernel: &str| {
        let mut source = source("1");
        source.flake.as_mut().unwrap().kernel = Some(kernel.to_owned());
        source
    };
    let mut staged = StagedSources::default();
    staged.rebase(system(&[("one", with_kernel("a"))]));
    staged.know("two", source("1"));
    staged.remove("one");
    staged.set_kernel("two", Some("b".to_owned()));

    staged.restore("one");
    assert_eq!(staged.flake("one").unwrap().kernel, None);
    assert_eq!(staged.new_kernel(), Some(("two", "b")));

    let mut changed = with_kernel("c");
    changed
        .flake
        .as_mut()
        .unwrap()
        .packages
        .insert("x".to_owned());
    staged.rebase(system(&[("one", changed)]));
    assert_eq!(staged.new_kernel(), Some(("two", "b")));
    assert_eq!(staged.flake("one").unwrap().kernel, None);

    staged.revert_kernel();
    assert!(!staged.is_changed());
}

#[test]
fn a_changed_key_is_a_change_of_its_own() {
    let mut staged = StagedSources::default();
    staged.rebase(system(&[("games", with_package("1", "osu"))]));

    staged.trust_cache("games", CACHE, Some(["a-2:other".to_owned()].into()));
    let changes = staged.system_changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
    staged.trust_cache("games", CACHE, None);
    assert_eq!(staged.system_changes().len(), 1);
    staged.trust_cache("games", CACHE, Some(caches()[CACHE].clone()));
    assert!(!staged.is_changed());
}

#[test]
fn what_the_system_uses_wins_over_what_was_remembered() {
    let mut staged = StagedSources::default();
    staged.know("games", source("1"));
    let mut without_cache = with_package("2", "osu");
    without_cache.caches.clear();

    staged.rebase(system(&[("games", without_cache)]));

    assert!(!staged.is_changed(), "{:?}", staged.system_changes());
    assert_eq!(staged.flake("games").unwrap().locked, locked("2"));
}

#[test]
fn repositories_are_found_whatever_the_letter_case() {
    let mut staged = StagedSources::default();
    staged.know("games", source("1"));
    let named = |text: &str| staged.named_for(&FlakeRef::parse(text).unwrap());
    assert_eq!(named("github:A/B"), Some("games"));
    assert_eq!(named("github:a/c"), None);
}

#[test]
fn removing_a_used_repository_waits_and_can_be_taken_back() {
    let mut staged = StagedSources::default();
    staged.rebase(system(&[("games", with_package("1", "osu"))]));

    staged.remove("games");
    assert!(staged.is_leaving("games"));
    assert!(staged.is_changed());
    assert_eq!(staged.packages().collect::<Vec<_>>(), [("games", "osu")]);
    assert!(staged.is_installed("games", "osu") && !staged.is_included("games", "osu"));

    let mut again = staged.clone();
    again.include("games", "osu");
    assert!(!again.is_changed());

    let mut discarded = staged.clone();
    discarded.discard();
    assert!(!discarded.is_changed() && !discarded.is_leaving("games"));

    staged.rebase(Sources::default());
    assert!(staged.names().is_empty());
}

#[test]
fn discarding_keeps_added_repositories_but_not_what_they_waited_for() {
    let mut staged = StagedSources::default();
    staged.know("games", source("1"));
    staged.include("games", "osu");
    staged.know(
        "cache",
        Source {
            flake: None,
            caches: caches(),
        },
    );
    assert_eq!(staged.written().iter().count(), 2);

    staged.discard();

    assert!(!staged.is_changed());
    assert_eq!(staged.names().into_iter().collect::<Vec<_>>(), ["games"]);
}

#[test]
fn waiting_changes_survive_what_happens_to_the_system() {
    let mut staged = StagedSources::default();
    staged.rebase(system(&[("games", with_package("1", "osu"))]));
    staged.include("games", "wine");
    staged.set_held("games", true);

    let mut updated = with_package("2", "osu");
    updated
        .flake
        .as_mut()
        .unwrap()
        .packages
        .insert("umu".to_owned());
    staged.rebase(system(&[
        ("games", updated),
        ("other", with_package("1", "x")),
    ]));

    let flake = staged.flake("games").unwrap();
    assert_eq!(flake.locked, locked("2"), "the system's revision wins");
    assert!(flake.held);
    assert_eq!(
        flake.packages.iter().collect::<Vec<_>>(),
        ["osu", "umu", "wine"]
    );
    assert!(staged.is_included("other", "x"));

    let applied = staged.written();
    staged.rebase(applied);
    assert!(!staged.is_changed());
}

#[test]
fn repository_the_system_stopped_using_stays_to_browse() {
    let mut staged = StagedSources::default();
    staged.rebase(system(&[("games", with_package("1", "osu"))]));
    staged.exclude("games", "osu");

    staged.rebase(Sources::default());

    assert!(!staged.is_changed());
    assert!(!staged.is_used("games"));
    assert!(staged.flake("games").is_some_and(Flake::is_idle));
}
