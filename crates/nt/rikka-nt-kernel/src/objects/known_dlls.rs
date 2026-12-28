use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use rikka_nt_abi::NtStatus;
use rikka_nt_hive::folded;
use rikka_nt_image::ApiSets;
use rikka_nt_shared::OnceLock;

use crate::images::LoadedImage;
use crate::session::{Session, read_flat};
use crate::text::from_utf16_bytes_lossy;
use crate::{Error, Result};

const LIST: &str =
    "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\KnownDLLs";

#[derive(Debug)]
struct Folder {
    prefix: &'static str,
    name: &'static str,
    known: OnceLock<HashSet<String>>,
}

#[derive(Debug)]
pub(super) struct KnownDlls([Folder; 2]);

impl Default for KnownDlls {
    fn default() -> Self {
        let folder = |prefix, name| Folder {
            prefix,
            name,
            known: OnceLock::new(),
        };
        Self([
            folder("\\KNOWNDLLS\\", "System32"),
            folder("\\KNOWNDLLS32\\", "SysWOW64"),
        ])
    }
}

impl KnownDlls {
    pub(super) fn open(&self, path: &str) -> Option<Result<Arc<LoadedImage>, NtStatus>> {
        let path = folded(path);
        let (file, folder) = { self.0.iter() }
            .find_map(|folder| Some((path.strip_prefix(folder.prefix)?, folder)))?;
        let known = folder.known.get_or_init(|| folder.gather());
        if !known.contains(file) {
            return None;
        }
        let image = Session::current().images.open(&folder.place_of(file)?);
        Some(image.map_err(|error| {
            tracing::warn!("failed to load known image: {error}");
            NtStatus::INVALID_IMAGE_FORMAT
        }))
    }
}

impl Folder {
    fn place_of(&self, file: &str) -> Option<PathBuf> {
        let volume = &Session::current().volume;
        let path = volume.resolve(&format!("Windows\\{}\\{file}", self.name));
        volume.layers().actual(&path).is_file().then_some(path)
    }

    fn gather(&self) -> HashSet<String> {
        let begun = Instant::now();
        let sets = ApiSets::parse(&Session::current().api_sets);
        let sets = sets.inspect_err(|error| tracing::warn!("cannot read interfaces: {error}"));
        let sets = sets.ok();
        let mut known = HashSet::new();
        let mut waiting = listed();
        while let Some(file) = waiting.pop() {
            let file = folded(&file);
            if known.contains(&file) {
                continue;
            }
            let Some(path) = self.place_of(&file) else {
                continue;
            };
            match needed_by(&path, sets.as_ref()) {
                Ok(needed) => waiting.extend(needed),
                Err(error) => {
                    tracing::debug!("{file} is no known library: {error}");
                    continue;
                }
            }
            known.insert(file);
        }
        tracing::debug!(self.name, count = known.len(), took = ?begun.elapsed(), "known libraries");
        known
    }
}

fn listed() -> Vec<String> {
    let list = Session::current().registry.open(None, LIST);
    let values = list.map(|key| key.values()).unwrap_or_else(|status| {
        tracing::warn!(%status, "no list of known libraries");
        Vec::new()
    });
    let names = values
        .iter()
        .map(|value| from_utf16_bytes_lossy(&value.data));
    names
        .map(|name| name.trim_end_matches('\0').to_owned())
        .collect()
}

fn needed_by(path: &Path, sets: Option<&ApiSets>) -> Result<Vec<String>> {
    let image = Session::current().images.open(path)?;
    let libraries = read_flat(&image, path)?.imported_libraries();
    let libraries = libraries.map_err(|source| Error::Image {
        path: path.to_owned(),
        source,
    })?;
    let hosts = libraries.into_iter().filter_map(|library| {
        if ApiSets::is_interface(&library.name) {
            Some(sets?.host(&library.name)?.to_owned())
        } else {
            Some(library.name)
        }
    });
    Ok(hosts.collect())
}
