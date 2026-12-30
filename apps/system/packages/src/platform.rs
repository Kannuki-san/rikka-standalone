use std::path::PathBuf;

use nix_sources::Shelves;
use nixpkgs_search::Pin;
use rikka_nix::Channel;

const SHELF: &str = "packages";
const OPTIONS: &str = "options";
const SOURCES: &str = "sources";
const LIBRARY: &str = "sources.json";

pub(crate) const SYSTEM: &str = "x86_64-linux";

pub(crate) fn pin() -> Pin {
    let version = rikka_nix::running_version().unwrap_or_default();
    Pin::new(Channel::detect().name(), &version)
}

pub(crate) fn catalog_cache() -> rikka_dirs::Result<PathBuf> {
    Ok(rikka_dirs::Paths::resolve()?.cache_dir().join(SHELF))
}

pub(crate) fn options_cache() -> rikka_dirs::Result<PathBuf> {
    Ok(catalog_cache()?.join(OPTIONS))
}

pub(crate) fn shelves() -> rikka_dirs::Result<Shelves> {
    Ok(Shelves::new(catalog_cache()?.join(SOURCES), SYSTEM))
}

pub(crate) fn library() -> rikka_dirs::Result<PathBuf> {
    let data = rikka_dirs::Paths::resolve()?.data_dir().join(SHELF);
    Ok(data.join(LIBRARY))
}
