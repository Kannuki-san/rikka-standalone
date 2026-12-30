use nix_sources::{Buildable, Error, Shelf, Shelves};
use nixpkgs_search::Cancel;
use rikka_nix::{FlakeKind, FlakeRef, LockedRef};

use crate::support::Nix;

const SYSTEM: &str = "x86_64-linux";
const METADATA: &str =
    r#"{"url": "github:a/b/1?narHash=sha256-a", "description": "Games", "lastModified": 12}"#;
const OUTLINE: &str = r#"{
  "packages": ["alpha", "beta", "hopeless", "odd", "typo"],
  "kernels": ["linuxPackages-fast"],
  "modules": ["default", "audio", "laptop"],
  "caches": ["https://b.cachix.org/", "https://cache.nixos.org", "https://attic.example/main", "http://plain.example"],
  "keys": [
    "b.cachix.org-1:nbjlureqMbRAxR1gJ/f3hxemL9svXaZF/Ees8vCUUs4=",
    "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY=",
    "main:WVGO7vsRMSEN+h7Lp7kv6SAmrkEXgUGbbXm7jMDjBuQ=",
    "not a key"
  ]
}"#;
const MODULES: &str = r#"{
  "default": [
    {"option": "services.audio.enable", "about": "Whether to enable fast\n audio..\n"},
    {"option": "services.audio.alsa.enable", "about": "ALSA"},
    {"option": "programs.game.enable", "about": "Whether to enable game."}
  ],
  "audio": [{"option": "services.audio.enable", "about": "Whether to enable fast audio."}],
  "laptop": []
}"#;

fn reference() -> FlakeRef {
    FlakeRef::parse("github:a/b").unwrap()
}

fn offering(nix: &Nix) {
    nix.answers("metadata", METADATA);
    nix.answers("outline", OUTLINE);
    nix.answers("modules", MODULES);
    nix.answers("kernels", r#"{"linuxPackages-fast": "7.4.0"}"#);
}

fn attributes(shelf: &Shelf) -> Vec<&str> {
    let catalog = &shelf.catalog;
    catalog
        .ids()
        .map(|id| catalog.entry(id).attribute)
        .collect()
}

#[test]
fn reads_what_a_repository_offers_around_its_broken_packages() {
    let nix = Nix::new();
    offering(&nix);
    let folder = tempfile::tempdir().unwrap();
    let shelves = Shelves::new(folder.path(), SYSTEM);

    let shelf = shelves
        .newest(FlakeKind::Plain, &reference(), &Cancel::new())
        .expect("it reads");

    assert_eq!(attributes(&shelf), ["alpha", "beta", "odd", "typo"]);
    let outline = &shelf.outline;
    assert_eq!(outline.description, "Games");
    assert_eq!(outline.kernels[0].version, "7.4.0");
    let features: Vec<(&str, &str, &str)> = outline
        .features
        .iter()
        .map(|feature| {
            (
                feature.module.as_str(),
                feature.title(),
                feature.about.as_str(),
            )
        })
        .collect();
    assert_eq!(
        features,
        [
            ("default", "game", ""),
            ("audio", "audio", "fast audio"),
            ("laptop", "laptop", ""),
        ],
        "options under another switch are left to it, and the narrowest module wins"
    );
    let caches: Vec<(&str, usize)> = outline
        .caches
        .iter()
        .map(|(address, keys)| (address.as_str(), keys.len()))
        .collect();
    assert_eq!(
        caches,
        [
            ("https://attic.example/main", 1),
            ("https://b.cachix.org", 1)
        ]
    );
}

#[test]
fn many_broken_packages_cost_only_themselves() {
    let nix = Nix::new();
    offering(&nix);
    let named = |kind: &'static str, count: usize| (0..count).map(move |at| format!("{kind}-{at}"));
    let scattered: Vec<String> = named("typo", 400)
        .chain(
            named("fine", 80)
                .zip(named("hopeless", 60))
                .flat_map(|(one, two)| [one, two]),
        )
        .collect();
    let outline = format!(
        r#"{{"packages": {scattered:?}, "kernels": [], "modules": [], "caches": [], "keys": []}}"#
    );
    nix.answers("outline", &outline);
    nix.answers("modules", "{}");
    nix.answers("kernels", "{}");
    let folder = tempfile::tempdir().unwrap();

    let shelf = Shelves::new(folder.path(), SYSTEM)
        .newest(FlakeKind::Plain, &reference(), &Cancel::new())
        .expect("it reads");

    assert_eq!(shelf.catalog.len(), 460);
}

#[test]
fn a_kernel_is_checked_with_the_driver_the_system_takes_from_it() {
    let nix = Nix::new();
    let folder = tempfile::tempdir().unwrap();
    let shelves = Shelves::new(folder.path(), SYSTEM);
    let locked = LockedRef::parse("github:a/b/1?narHash=sha256-a").unwrap();
    let kernel = Buildable::Kernel {
        attribute: "linuxPackages-fast".to_owned(),
        driver: Some("nvidiaPackages.stable".to_owned()),
    };
    let check = || shelves.check(FlakeKind::Plain, &locked, &kernel, &Cancel::new());

    nix.answers("failure", "error: Package ‘nvidia’ has an unfree license");
    let refused = check().expect_err("it cannot be built");
    assert!(refused.reason().contains("unfree"), "{refused}");
    nix.answers(
        "check-kernel",
        r#"["/nix/store/k.drv", "/nix/store/n.drv"]"#,
    );
    check().expect("it can be built");
}

#[test]
fn a_revision_is_read_once_until_it_is_dropped() {
    let nix = Nix::new();
    offering(&nix);
    let folder = tempfile::tempdir().unwrap();
    let shelves = Shelves::new(folder.path(), SYSTEM);
    let read = shelves
        .newest(FlakeKind::Plain, &reference(), &Cancel::new())
        .expect("it reads");
    let calls = nix.calls();

    let open = || shelves.open(FlakeKind::Plain, &read.locked, &Cancel::new());
    assert_eq!(open().expect("it opens").outline, read.outline);
    shelves.keep_only([&read.locked]);
    open().expect("it is still kept");
    assert_eq!(nix.calls(), calls, "nix is not asked again");

    let other = LockedRef::parse("github:a/b/2?narHash=sha256-b").unwrap();
    shelves.keep_only([&other]);
    open().expect("it reads again");
    assert!(nix.calls() > calls);
}

#[test]
fn failures_say_what_is_wrong_with_the_repository() {
    let nix = Nix::new();
    let folder = tempfile::tempdir().unwrap();
    let shelves = Shelves::new(folder.path(), SYSTEM);
    let newest = || {
        shelves
            .newest(FlakeKind::Plain, &reference(), &Cancel::new())
            .expect_err("it fails")
    };

    nix.answers(
        "failure",
        "error: source tree referenced by 'github:a/b' does not contain a '/flake.nix' file",
    );
    assert!(matches!(newest(), Error::NotAFlake(_)));
    nix.answers(
        "failure",
        "error: unable to download 'https://api.github.com/repos/a/b': HTTP error 404",
    );
    assert!(matches!(newest(), Error::NotFound(_)));
    for elsewhere in [
        "error: unable to download 'https://api.github.com/repos/a/b': Could not connect to server",
        "error: unable to download 'https://api.github.com/repos/a/b': HTTP error 403",
    ] {
        nix.answers("failure", elsewhere);
        assert!(matches!(newest(), Error::Search(_)), "{elsewhere}");
    }

    nix.answers("metadata", METADATA);
    nix.answers(
        "outline",
        r#"{"packages": [], "kernels": [], "modules": [], "caches": [], "keys": []}"#,
    );
    assert!(matches!(newest(), Error::Empty(_)));

    let checked = shelves.check(
        FlakeKind::Plain,
        &LockedRef::parse("github:a/b/1?narHash=sha256-a").unwrap(),
        &Buildable::Package("alpha".to_owned()),
        &Cancel::new(),
    );
    assert!(checked.is_err());
}
