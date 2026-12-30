use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use nixpkgs_catalog::Catalog;
use nixpkgs_search::{Cancel, client_builder};
use rikka_file_format::JsonFormat;
use rikka_nix::{FlakeKind, FlakeMetadata, FlakeRef, LockedRef};
use serde_json::json;

use crate::error::{Error, Result};
use crate::evaluator::{Buildable, Evaluator};
use crate::outline::{self, Kernel, Outline};

const FORMAT: JsonFormat = JsonFormat::new("rikka-package-shelf");
const OUTLINE: &str = "json";
const CATALOG: &str = "catalog";
const LONGEST_STEM: usize = 160;

const USER_REPOSITORIES: &str =
    "https://raw.githubusercontent.com/nix-community/nur-search/master/data/packages.json";
const USER_REPOSITORIES_BYTES: usize = 1 << 28;

/// One revision of a repository, read: its packages and what else it offers.
#[derive(Debug)]
pub struct Shelf {
    pub locked: LockedRef,
    pub outline: Outline,
    pub catalog: Catalog,
}

/// Reads repositories, and keeps what it read on disk by revision.
#[derive(Clone, Debug)]
pub struct Shelves {
    folder: PathBuf,
    system: String,
}

impl Shelves {
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>, system: impl Into<String>) -> Self {
        Self {
            folder: folder.into(),
            system: system.into(),
        }
    }

    /// Reads the newest revision of a repository.
    pub fn newest(&self, kind: FlakeKind, reference: &FlakeRef, cancel: &Cancel) -> Result<Shelf> {
        let metadata = self.evaluator(cancel).metadata(reference)?;
        match self.load(&metadata.locked) {
            Some(shelf) => Ok(shelf),
            None => self.read(kind, metadata, cancel),
        }
    }

    /// Reads one revision of a repository.
    pub fn open(&self, kind: FlakeKind, locked: &LockedRef, cancel: &Cancel) -> Result<Shelf> {
        if let Some(shelf) = self.load(locked) {
            return Ok(shelf);
        }
        let reference = FlakeRef::from(locked.clone());
        let metadata = FlakeMetadata {
            locked: locked.clone(),
            ..self.evaluator(cancel).metadata(&reference)?
        };
        self.read(kind, metadata, cancel)
    }

    /// Fails when something cannot be built, before anything is built.
    pub fn check(
        &self,
        kind: FlakeKind,
        locked: &LockedRef,
        buildable: &Buildable,
        cancel: &Cancel,
    ) -> Result<()> {
        self.evaluator(cancel).check(kind, locked, buildable)
    }

    /// Removes every kept revision but these.
    pub fn keep_only<'a>(&self, revisions: impl IntoIterator<Item = &'a LockedRef>) {
        let kept: BTreeSet<String> = revisions.into_iter().map(stem).collect();
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            let is_kept = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| kept.contains(stem));
            if !is_kept
                && path.is_file()
                && let Err(error) = std::fs::remove_file(&path)
            {
                tracing::warn!(%error, path = %path.display(), "failed to remove a stale shelf");
            }
        }
    }

    fn evaluator<'a>(&'a self, cancel: &'a Cancel) -> Evaluator<'a> {
        Evaluator::new(&self.system, cancel)
    }

    fn load(&self, locked: &LockedRef) -> Option<Shelf> {
        let path = self.path(locked);
        let outline = FORMAT.load(path.with_added_extension(OUTLINE)).ok()?;
        let catalog = Catalog::load(&path.with_added_extension(CATALOG)).ok()?;
        Some(Shelf {
            locked: locked.clone(),
            outline,
            catalog,
        })
    }

    fn read(&self, kind: FlakeKind, metadata: FlakeMetadata, cancel: &Cancel) -> Result<Shelf> {
        let path = self.path(&metadata.locked);
        let into = path.with_added_extension(CATALOG);
        let named = metadata.locked.to_string();
        let (outline, catalog) = match kind {
            FlakeKind::Plain => self.evaluated(metadata.clone(), &into, cancel)?,
            FlakeKind::Nur => user_repositories(metadata.clone(), &into, cancel)?,
        };
        let idle = outline.features.is_empty() && outline.kernels.is_empty();
        if idle && catalog.is_empty() {
            return Err(Error::Empty(named));
        }
        FORMAT.save(path.with_added_extension(OUTLINE), &outline)?;
        Ok(Shelf {
            locked: metadata.locked,
            outline,
            catalog,
        })
    }

    fn evaluated(
        &self,
        metadata: FlakeMetadata,
        into: &Path,
        cancel: &Cancel,
    ) -> Result<(Outline, Catalog)> {
        let evaluator = self.evaluator(cancel);
        let FlakeMetadata {
            locked,
            description,
            last_modified,
        } = metadata;
        let names = evaluator.names(&locked)?;
        let kernels = evaluator
            .kernels(&locked, &names.kernels)?
            .into_iter()
            .map(|(attribute, version)| Kernel { attribute, version })
            .collect();
        let modules = evaluator.modules(&locked, &names.modules)?;
        let packages = evaluator.packages(&locked, &names.packages)?;

        let index = serde_json::to_vec(&json!({ "packages": packages }))?;
        let catalog = Catalog::build(index.as_slice(), locked.as_str(), into, &cancel.token())?;
        let outline = Outline {
            description,
            last_modified,
            features: outline::features(modules),
            kernels,
            caches: outline::caches(names.caches, names.keys),
        };
        Ok((outline, catalog))
    }

    fn path(&self, locked: &LockedRef) -> PathBuf {
        self.folder.join(stem(locked))
    }
}

fn user_repositories(
    metadata: FlakeMetadata,
    into: &Path,
    cancel: &Cancel,
) -> Result<(Outline, Catalog)> {
    let index = client_builder()
        .build()?
        .blocking()
        .get(USER_REPOSITORIES)
        .cancel_token(cancel.token())
        .send()?
        .error_for_status()?
        .bytes_limited(USER_REPOSITORIES_BYTES)?;
    let catalog = Catalog::build(
        index.as_ref(),
        metadata.locked.as_str(),
        into,
        &cancel.token(),
    )?;
    let outline = Outline {
        description: metadata.description,
        last_modified: metadata.last_modified,
        ..Outline::default()
    };
    Ok((outline, catalog))
}

fn stem(locked: &LockedRef) -> String {
    let plain: String = locked
        .as_str()
        .chars()
        .map(|ch| match ch.is_ascii_alphanumeric() {
            true => ch,
            false => '-',
        })
        .collect();
    plain[plain.len().saturating_sub(LONGEST_STEM)..].to_owned()
}
