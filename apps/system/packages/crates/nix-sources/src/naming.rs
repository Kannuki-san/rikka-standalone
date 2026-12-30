use crate::address::Address;
use crate::cachix;
use crate::recommended::Recommended;

const ANONYMOUS: &str = "repository";
const ARCHIVE_FOLDERS: [&str; 2] = ["archive", "releases"];

/// A short name for a repository that `is_taken` does not refuse.
#[must_use]
pub fn unused_name(address: &Address, is_taken: impl Fn(&str) -> bool) -> String {
    let (owner, name) = parts(address);
    let owned = match owner.is_empty() {
        true => name.clone(),
        false => format!("{owner}-{name}"),
    };
    let numbered = (2..).map(|number: u32| format!("{owned}-{number}"));
    [name, owned.clone()]
        .into_iter()
        .chain(numbered)
        .find(|name| !is_taken(name))
        .expect("the numbered names never end")
}

fn parts(address: &Address) -> (String, String) {
    let text = match address {
        Address::Cache(cache) => {
            let named = cachix::name(&cache.url)
                .unwrap_or_else(|| cache.url.trim_start_matches("https://"));
            return (String::new(), plain(named));
        }
        Address::Flake { reference, .. } => {
            if let Some(entry) = Recommended::of(reference) {
                return (String::new(), entry.name.to_owned());
            }
            reference.as_str()
        }
    };
    let whole = text.split('?').next().unwrap_or(text);
    let segments: Vec<&str> = match whole.split_once("://") {
        Some((_, rest)) => rest.split('/').skip(1).collect(),
        None => whole
            .split_once(':')
            .map_or(whole, |(_, rest)| rest)
            .split('/')
            .collect(),
    };
    let segments = match segments.as_slice() {
        ["f", rest @ ..] => rest,
        segments => segments,
    };
    let project = segments
        .iter()
        .position(|segment| ARCHIVE_FOLDERS.contains(segment))
        .map_or(segments, |at| &segments[..at]);
    match project {
        [owner, name, ..] => (plain(owner), plain(name)),
        [name] => (String::new(), plain(name)),
        [] => (String::new(), ANONYMOUS.to_owned()),
    }
}

fn plain(name: &str) -> String {
    let name = name.strip_suffix(".git").unwrap_or(name);
    let dashed: String = name
        .replace("%2F", "-")
        .chars()
        .map(|ch| match ch.is_ascii_alphanumeric() {
            true => ch.to_ascii_lowercase(),
            false => '-',
        })
        .collect();
    let joined: Vec<&str> = dashed.split('-').filter(|part| !part.is_empty()).collect();
    match joined.is_empty() {
        true => ANONYMOUS.to_owned(),
        false => joined.join("-"),
    }
}
