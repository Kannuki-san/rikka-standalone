use std::collections::{BTreeMap, BTreeSet};

use rikka_nix_edit::Document;
use rikka_nixos_layout::{
    Error, Flake, FlakeKind, FlakeMetadata, FlakeRef, LockedRef, Module, Source, Sources,
};

const LOCKED: &str = "github:fufexan/nix-gaming/055d288d70dbb04f3de5a35159d8e529c7731bea?narHash=sha256-LQoTgOehoXv861JHcll1hjajVYV6gXPDfE9JN1y2pPI%3D";

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn flake(kind: FlakeKind) -> Flake {
    Flake::new(
        kind,
        FlakeRef::parse("github:fufexan/nix-gaming").unwrap(),
        LockedRef::parse(LOCKED).unwrap(),
    )
}

#[test]
fn sources_survive_a_round_trip_through_nix() {
    let gaming = Source {
        flake: Some(Flake {
            held: true,
            packages: set(&["osu-stable", "2048 \"${x}\""]),
            features: BTreeMap::from([
                (
                    "pipewireLowLatency".to_owned(),
                    set(&["services.pipewire.lowLatency.enable"]),
                ),
                ("lenovo-thinkpad.x1".to_owned(), BTreeSet::new()),
            ]),
            kernel: Some("linuxPackages-cachyos-latest".to_owned()),
            ..flake(FlakeKind::Plain)
        }),
        caches: BTreeMap::from([(
            "https://nix-gaming.cachix.org".to_owned(),
            set(&["nix-gaming.cachix.org-1:nbjlureqMbRAxR1gJ/f3hxemL9svXaZF/Ees8vCUUs4="]),
        )]),
    };
    let nur = Source {
        flake: Some(Flake {
            packages: set(&["mic92.hello-nur"]),
            ..flake(FlakeKind::Nur)
        }),
        ..Source::default()
    };
    let cache = Source {
        flake: None,
        caches: BTreeMap::from([("https://a.example".to_owned(), set(&["a:1=", "b:2="]))]),
    };
    let sources: Sources = [
        ("nix-gaming".to_owned(), gaming),
        ("nur".to_owned(), nur),
        ("a.example".to_owned(), cache),
    ]
    .into_iter()
    .collect();

    let document = sources.document().unwrap();

    rikka_test_nixfmt::assert_formatted(document.source());
    let read = Document::parse(document.source()).unwrap();
    assert_eq!(Sources::read(&read).unwrap(), sources, "{document}");
}

#[test]
fn no_sources_leave_the_module_blank() {
    let blank = Module::Sources.blank();
    let sources = Sources::read(&blank).unwrap();
    assert!(sources.is_empty());
    assert_eq!(sources.document().unwrap(), blank);
}

#[test]
fn half_a_flake_is_refused() {
    for body in [
        "{ a.flake = \"github:a/b\"; }",
        &format!("{{ a.locked = \"{LOCKED}\"; }}"),
        "{ a.flake = \"github:a/b\"; a.locked = \"github:a/b\"; }",
        "{ a.caches.\"https://a\" = 1; }",
    ] {
        let document = Document::parse(body).unwrap();
        assert!(Sources::read(&document).is_err(), "{body}");
    }
}

#[test]
fn references_name_servers_and_never_files_or_flags() {
    for taken in [
        "github:NixOS/nixpkgs/nixos-unstable",
        "gitlab:pi-lar/neuropil",
        "sourcehut:~alexdavid/jail.nix",
        "git+https://codeberg.org/a/b?ref=main",
        "https://flakehub.com/f/gmodena/nix-flatpak/*.tar.gz",
    ] {
        assert!(FlakeRef::parse(taken).is_ok(), "{taken}");
    }
    for refused in [
        "",
        "nixpkgs",
        "--impure",
        "/etc/nixos",
        "path:/etc/nixos",
        "git+file:///etc/nixos",
        "http://a.example/b.tar.gz",
        "github:",
        "https:///etc",
        "github:a/b --impure",
        "github:a/b\"; x = \"",
        "github:a/b#hello",
    ] {
        assert!(
            matches!(FlakeRef::parse(refused), Err(Error::FlakeRef(_))),
            "{refused}"
        );
    }
}

#[test]
fn metadata_names_the_locked_revision() {
    let answer = format!(
        r#"{{"url": "{LOCKED}", "description": "Gaming on Nix", "lastModified": 1798622706, "locks": {{}}}}"#
    );
    assert_eq!(
        FlakeMetadata::read(answer.as_bytes()).unwrap(),
        FlakeMetadata {
            locked: LockedRef::parse(LOCKED).unwrap(),
            description: "Gaming on Nix".to_owned(),
            last_modified: Some(1_798_622_706),
        }
    );

    let moving = br#"{"url": "github:fufexan/nix-gaming"}"#;
    assert!(matches!(
        FlakeMetadata::read(moving),
        Err(Error::Unlocked(_))
    ));
}
