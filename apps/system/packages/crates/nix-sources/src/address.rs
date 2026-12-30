use std::collections::BTreeSet;

use rikka_net::Url;
use rikka_nix::{FlakeKind, FlakeRef};

use crate::cachix;
use crate::key;

const FLAKE_SCHEMES: [&str; 4] = ["github:", "gitlab:", "sourcehut:", "git+https://"];
const ARCHIVES: [&str; 6] = [".tar.gz", ".tgz", ".tar.xz", ".tar.zst", ".tar.bz2", ".zip"];
const FORGES: [&str; 5] = [
    "github.com",
    "gitlab.com",
    "codeberg.org",
    "git.sr.ht",
    "flakehub.com",
];
const WEB: &str = "https://";
const NIXPKGS: &str = "nixos/nixpkgs";
const NUR: &str = "nix-community/nur";
const NUR_REFERENCE: &str = "github:nix-community/NUR";
const CACHIX_USE: [&str; 2] = ["cachix", "use"];

/// What a pasted text points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Flake {
        kind: FlakeKind,
        reference: FlakeRef,
    },
    Cache(CacheAddress),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheAddress {
    pub url: String,
    pub keys: BTreeSet<String>,
}

impl Address {
    /// Finds a repository or a binary cache in what someone copied: a web page,
    /// a flake reference, a `cachix use` line or a piece of a README.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let words: Vec<&str> = text
            .split(|ch: char| ch.is_whitespace() || "\"'`;,<>[](){}|".contains(ch))
            .filter(|word| !word.is_empty())
            .collect();
        if let [first, second, name, ..] = words.as_slice()
            && [*first, *second] == CACHIX_USE
            && let Some(url) = cachix::address(name)
        {
            return Some(Self::Cache(CacheAddress {
                url,
                keys: BTreeSet::new(),
            }));
        }

        let keys: BTreeSet<String> = words
            .iter()
            .filter(|word| key::is_public_key(word))
            .map(|word| (*word).to_owned())
            .collect();
        let read: Vec<Self> = words
            .iter()
            .filter_map(|word| match keys.is_empty() {
                true => named(word),
                false => named(word).or_else(|| cache(word)),
            })
            .collect();
        let flake = read
            .iter()
            .find(|address| matches!(address, Self::Flake { .. }))
            .cloned();
        if let Some(flake) = flake {
            return Some(flake);
        }
        let cache = read.into_iter().find_map(|address| match address {
            Self::Cache(cache) => Some(cache),
            Self::Flake { .. } => None,
        });
        match (cache, words.as_slice()) {
            (Some(cache), _) => Some(Self::Cache(CacheAddress { keys, ..cache })),
            (None, [only]) => shorthand(only).or_else(|| cache_page(only)),
            (None, _) => None,
        }
    }
}

fn flake(reference: &str) -> Option<Address> {
    let reference = reference.split('#').next().unwrap_or(reference);
    let lowered = reference.to_ascii_lowercase();
    let repository = lowered.strip_prefix("github:").unwrap_or_default();
    let names = |repository: &str, name: &str| {
        repository == name
            || repository
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(['/', '?']))
    };
    if names(repository, NIXPKGS) {
        return None;
    }
    let (kind, reference) = match names(repository, NUR) {
        true => (FlakeKind::Nur, NUR_REFERENCE),
        false => (FlakeKind::Plain, reference),
    };
    Some(Address::Flake {
        kind,
        reference: FlakeRef::parse(reference).ok()?,
    })
}

fn named(word: &str) -> Option<Address> {
    if FLAKE_SCHEMES.iter().any(|scheme| word.starts_with(scheme)) {
        return flake(word);
    }
    let url = web(word)?;
    let host = url.host_str()?;
    let path: Vec<&str> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect();

    if let Some(url) = cachix::of_page(host, &path) {
        return Some(Address::Cache(CacheAddress {
            url,
            keys: BTreeSet::new(),
        }));
    }
    match (host, path.as_slice()) {
        ("nur.nix-community.org", _) => flake(NUR_REFERENCE),
        ("github.com", [owner, repository, rest @ ..]) => {
            let branch = match rest {
                ["tree", branch @ ..] if !branch.is_empty() => {
                    format!("/{}", branch.join("%2F"))
                }
                _ => String::new(),
            };
            flake(&format!("github:{owner}/{}{branch}", bare(repository)))
        }
        ("gitlab.com", [_, _, ..]) => {
            let project: Vec<&str> = path
                .iter()
                .take_while(|segment| **segment != "-")
                .copied()
                .collect();
            let (repository, groups) = project.split_last()?;
            flake(&format!(
                "gitlab:{}/{}",
                groups.join("%2F"),
                bare(repository)
            ))
        }
        ("git.sr.ht", [owner, repository, ..]) => flake(&format!("sourcehut:{owner}/{repository}")),
        ("flakehub.com", ["flake" | "f", owner, project]) => flake(&format!(
            "https://flakehub.com/f/{owner}/{project}/*.tar.gz"
        )),
        _ if ARCHIVES.iter().any(|end| url.path().ends_with(end)) => flake(url.as_str()),
        ("codeberg.org", [owner, repository, ..]) => {
            flake(&format!("git+https://{host}/{owner}/{}", bare(repository)))
        }
        _ if url.path().ends_with(".git") => flake(&format!("git+{url}")),
        _ => None,
    }
}

fn web(word: &str) -> Option<Url> {
    let url = match word.split_once("://") {
        Some(("https" | "http", rest)) => Url::parse(&format!("{WEB}{rest}")).ok()?,
        Some(_) => return None,
        None => {
            let host = word.split('/').next()?;
            if !host.contains('.') || !word.contains('/') && !host.ends_with(".cachix.org") {
                return None;
            }
            Url::parse(&format!("{WEB}{word}")).ok()?
        }
    };
    (url.username().is_empty() && url.password().is_none()).then_some(url)
}

fn bare(repository: &str) -> &str {
    repository.strip_suffix(".git").unwrap_or(repository)
}

fn shorthand(word: &str) -> Option<Address> {
    let (owner, repository) = word.split_once('/')?;
    let plain = |name: &str| {
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    };
    match plain(owner) && !owner.contains('.') && plain(repository) {
        true => flake(&format!("github:{owner}/{repository}")),
        false => None,
    }
}

fn cache(word: &str) -> Option<Address> {
    word.starts_with(WEB).then(|| cache_page(word)).flatten()
}

fn cache_page(word: &str) -> Option<Address> {
    if !word.starts_with(WEB) {
        return None;
    }
    let url = web(word)?;
    let is_page = url.query().is_some() || url.host_str().is_none_or(|host| FORGES.contains(&host));
    (!is_page).then(|| {
        Address::Cache(CacheAddress {
            url: url.as_str().trim_end_matches('/').to_owned(),
            keys: BTreeSet::new(),
        })
    })
}
