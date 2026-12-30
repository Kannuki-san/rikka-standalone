use std::collections::BTreeSet;

use nixpkgs_search::Cancel;
use rikka_net::StatusCode;
use rikka_net::blocking::Client;
use serde::Deserialize;

use crate::error::{Error, Result};
use crate::key;

const DOMAIN: &str = ".cachix.org";
const API: &str = "https://app.cachix.org/api/v1/cache/";
const PAGES: [&str; 2] = ["app.cachix.org", "www.cachix.org"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cache {
    public_signing_keys: Vec<String>,
}

pub(crate) fn address(name: &str) -> Option<String> {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
    plain.then(|| format!("https://{name}{DOMAIN}"))
}

pub(crate) fn of_page(host: &str, path: &[&str]) -> Option<String> {
    match path {
        ["cache", name, ..] if PAGES.contains(&host) => address(name),
        _ if PAGES.contains(&host) => None,
        _ => address(host.strip_suffix(DOMAIN)?),
    }
}

pub(crate) fn name(url: &str) -> Option<&str> {
    url.strip_prefix("https://")?.strip_suffix(DOMAIN)
}

pub(crate) fn keys(client: &Client, name: &str, cancel: &Cancel) -> Result<BTreeSet<String>> {
    let answered = client
        .get(format!("{API}{name}"))
        .cancel_token(cancel.token())
        .send()?;
    if answered.status() == StatusCode::NOT_FOUND {
        return Err(Error::NoCache(name.to_owned()));
    }
    let cache: Cache = answered.error_for_status()?.json()?;
    Ok(cache
        .public_signing_keys
        .into_iter()
        .filter(|signing| key::is_public_key(signing))
        .collect())
}
