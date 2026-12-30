use nix_sources::{Address, RECOMMENDED, Recommended, unused_name};
use rikka_nix::FlakeKind;

const KEY: &str = "nix-gaming.cachix.org-1:nbjlureqMbRAxR1gJ/f3hxemL9svXaZF/Ees8vCUUs4=";

fn flake(text: &str) -> String {
    match Address::read(text) {
        Some(Address::Flake { reference, .. }) => reference.to_string(),
        other => panic!("{text}: {other:?}"),
    }
}

fn cache(text: &str) -> (String, Vec<String>) {
    match Address::read(text) {
        Some(Address::Cache(cache)) => (cache.url, cache.keys.into_iter().collect()),
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn reads_repositories_from_whatever_was_copied() {
    let gaming = "github:fufexan/nix-gaming";
    for (text, expected) in [
        ("https://github.com/fufexan/nix-gaming", gaming),
        ("http://github.com/fufexan/nix-gaming.git", gaming),
        ("github.com/fufexan/nix-gaming/", gaming),
        (
            "https://github.com/fufexan/nix-gaming/blob/master/README.md",
            gaming,
        ),
        (
            "https://github.com/fufexan/nix-gaming?tab=readme-ov-file#install",
            gaming,
        ),
        ("  fufexan/nix-gaming\n", gaming),
        ("github:fufexan/nix-gaming#osu-stable", gaming),
        ("nix run github:fufexan/nix-gaming#osu-stable", gaming),
        (
            "inputs = {\n  nixpkgs.url = \"github:NixOS/nixpkgs/nixos-unstable\";\n  nix-gaming.url = \"github:fufexan/nix-gaming\";\n};",
            gaming,
        ),
        (
            "https://github.com/chaotic-cx/nyx/tree/nyxpkgs-unstable",
            "github:chaotic-cx/nyx/nyxpkgs-unstable",
        ),
        (
            "https://github.com/a/b/tree/feature/x",
            "github:a/b/feature%2Fx",
        ),
        (
            "https://gitlab.com/group/sub/project/-/tree/main",
            "gitlab:group%2Fsub/project",
        ),
        (
            "https://git.sr.ht/~alexdavid/jail.nix",
            "sourcehut:~alexdavid/jail.nix",
        ),
        (
            "https://codeberg.org/raboof/nix-dkimdo",
            "git+https://codeberg.org/raboof/nix-dkimdo",
        ),
        (
            "https://git.example.org/a/b.git",
            "git+https://git.example.org/a/b.git",
        ),
        (
            "https://flakehub.com/flake/gmodena/nix-flatpak",
            "https://flakehub.com/f/gmodena/nix-flatpak/*.tar.gz",
        ),
        (
            "https://github.com/musnix/musnix/archive/master.tar.gz",
            "github:musnix/musnix",
        ),
    ] {
        assert_eq!(flake(text), expected, "{text}");
    }
}

#[test]
fn user_repository_is_recognised_by_every_name() {
    for text in [
        "https://github.com/nix-community/NUR",
        "github:nix-community/nur",
        "https://nur.nix-community.org/repos/mic92/",
    ] {
        assert!(
            matches!(
                Address::read(text),
                Some(Address::Flake {
                    kind: FlakeKind::Nur,
                    ..
                })
            ),
            "{text}"
        );
    }
}

#[test]
fn reads_binary_caches_with_the_keys_beside_them() {
    let gaming = "https://nix-gaming.cachix.org".to_owned();
    for text in [
        "https://nix-gaming.cachix.org",
        "nix-gaming.cachix.org",
        "https://app.cachix.org/cache/nix-gaming#pull",
        "cachix use nix-gaming",
    ] {
        assert_eq!(cache(text), (gaming.clone(), Vec::new()), "{text}");
    }
    let settings = format!(
        "nix.settings = {{\n  substituters = [\"https://nix-gaming.cachix.org\"];\n  trusted-public-keys = [\"{KEY}\"];\n}};"
    );
    assert_eq!(cache(&settings), (gaming, vec![KEY.to_owned()]));
    assert_eq!(
        cache(&format!("https://cache.example.org/main {KEY}")),
        (
            "https://cache.example.org/main".to_owned(),
            vec![KEY.to_owned()]
        )
    );
    assert_eq!(
        cache("https://cache.example.org/main/").0,
        "https://cache.example.org/main"
    );
}

#[test]
fn words_to_search_for_are_no_address() {
    for text in [
        "",
        "   ",
        "firefox",
        "anime game launcher",
        "github:NixOS/nixpkgs",
        "https://github.com/NixOS/nixpkgs",
        "/etc/nixos",
        "path:/etc/nixos",
        "ftp://example.org/a",
        "https://user:secret@example.org/a.tar.gz",
        "github.com",
    ] {
        assert_eq!(Address::read(text), None, "{text:?}");
    }
}

#[test]
fn names_are_short_and_never_taken_twice() {
    let named = |text: &str, taken: &[&str]| {
        unused_name(&Address::read(text).expect(text), |name| {
            taken.contains(&name)
        })
    };
    assert_eq!(named("fufexan/nix-gaming", &[]), "nix-gaming");
    assert_eq!(named("ezKEa/aagl-gtk-on-nix", &[]), "aagl");
    assert_eq!(named("numtide/llm-agents.nix", &["x"]), "llm-agents");
    assert_eq!(named("someone/jail.nix", &[]), "jail-nix");
    assert_eq!(
        named("https://flakehub.com/flake/gmodena/nix-flatpak", &[]),
        "nix-flatpak"
    );
    assert_eq!(named("cachix use garnix", &[]), "garnix");
    assert_eq!(
        named("other/nix-gaming", &["nix-gaming"]),
        "other-nix-gaming"
    );
    assert_eq!(
        named("other/nix-gaming", &["nix-gaming", "other-nix-gaming"]),
        "other-nix-gaming-2"
    );
}

#[test]
fn recommended_caches_are_vouched_for_by_key() {
    for entry in &RECOMMENDED {
        assert_eq!(Recommended::of(&entry.reference()), Some(entry));
        assert!(entry.vouches_for(&entry.caches()), "{}", entry.name);
        let mut swapped = entry.caches();
        for keys in swapped.values_mut() {
            *keys = ["other-1:nbjlureqMbRAxR1gJ/f3hxemL9svXaZF/Ees8vCUUs4=".to_owned()].into();
        }
        assert_eq!(
            entry.vouches_for(&swapped),
            swapped.is_empty(),
            "{}",
            entry.name
        );
    }
}
