use nixpkgs_search::{Cancel, client_builder};
use rikka_nix::Caches;

use crate::address::CacheAddress;
use crate::cachix;
use crate::error::{Error, Result};

const INFO: &str = "nix-cache-info";
const STORE: &str = "StoreDir: /nix/store";

/// Asks a binary cache whether it is one, and Cachix for the keys of its caches.
pub fn probe_cache(address: &CacheAddress, cancel: &Cancel) -> Result<Caches> {
    let client = client_builder().build()?.blocking();
    let keys = match cachix::name(&address.url) {
        Some(name) if address.keys.is_empty() => cachix::keys(&client, name, cancel)?,
        _ => address.keys.clone(),
    };
    let info = client
        .get(format!("{}/{INFO}", address.url))
        .cancel_token(cancel.token())
        .send()?;
    if !info.is_success() || !info.text()?.lines().any(|line| line.trim() == STORE) {
        return Err(Error::NoCache(address.url.clone()));
    }
    match keys.is_empty() {
        true => Err(Error::NoKey(address.url.clone())),
        false => Ok(Caches::from([(address.url.clone(), keys)])),
    }
}
