use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;

use rikka_file_format::JsonFormat;
use rikka_nix::{Caches, Flake, FlakeKind, FlakeRef, LockedRef, Source};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::staged::StagedSources;

const FORMAT: JsonFormat = JsonFormat::new("rikka-package-sources");

/// A repository the person added, whether or not the system uses it yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub kind: FlakeKind,
    pub reference: FlakeRef,
    pub locked: LockedRef,
    /// The binary caches the person agreed to, with the keys they agreed to.
    pub trusted: Caches,
    /// When the newest revision was last looked up, in seconds since the epoch.
    pub checked: u64,
}

impl Known {
    #[must_use]
    pub fn source(&self) -> Source {
        Source {
            flake: Some(Flake::new(
                self.kind,
                self.reference.clone(),
                self.locked.clone(),
            )),
            caches: self.trusted.clone(),
        }
    }
}

/// The repositories the person added, by name, in a file of their own.
#[derive(Clone, Debug)]
pub struct Library {
    file: PathBuf,
    known: BTreeMap<String, Known>,
}

impl Library {
    pub fn open(file: impl Into<PathBuf>) -> Self {
        let file = file.into();
        let known = match FORMAT.load(&file) {
            Ok(known) => known,
            Err(rikka_file_format::Error::Read { source, .. })
                if source.kind() == ErrorKind::NotFound =>
            {
                BTreeMap::new()
            }
            Err(error) => {
                tracing::warn!(%error, "failed to read the added repositories");
                if let Err(error) = rikka_fs::set_aside(&file, &[]) {
                    tracing::warn!(%error, "failed to keep the unreadable repositories");
                }
                BTreeMap::new()
            }
        };
        Self { file, known }
    }

    #[must_use]
    pub fn known(&self) -> &BTreeMap<String, Known> {
        &self.known
    }

    pub fn looked_up(&mut self, name: &str, now: u64) {
        if let Some(known) = self.known.get_mut(name) {
            known.checked = now;
        }
    }

    /// Takes over which repositories there are, at which revision and with
    /// which caches. What the system uses is remembered as the system has it,
    /// so a waiting change is only remembered once it is applied.
    ///
    /// Returns whether anything changed.
    pub fn follow(&mut self, sources: &StagedSources, now: u64) -> bool {
        let known: BTreeMap<String, Known> = sources
            .settled()
            .filter_map(|(name, source)| {
                let flake = source.flake.as_ref()?;
                let checked = self
                    .known
                    .get(name)
                    .filter(|known| known.locked == flake.locked)
                    .map_or(now, |known| known.checked);
                let known = Known {
                    kind: flake.kind,
                    reference: flake.reference.clone(),
                    locked: flake.locked.clone(),
                    trusted: source.caches.clone(),
                    checked,
                };
                Some((name.to_owned(), known))
            })
            .collect();
        let changed = known != self.known;
        self.known = known;
        changed
    }

    pub fn save(&self) -> Result<()> {
        Ok(FORMAT.save(&self.file, &self.known)?)
    }
}
