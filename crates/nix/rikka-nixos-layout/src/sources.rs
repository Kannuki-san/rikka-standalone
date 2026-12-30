use std::collections::{BTreeMap, BTreeSet};

use rikka_nix_edit::{AttrPath, Document, Entry, Expr, FromNix, Set};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::flake_ref::{FlakeRef, LockedRef};
use crate::module::Module;

const FLAKE: &str = "flake";
const LOCKED: &str = "locked";
const NUR: &str = "nur";
const HELD: &str = "held";
const PACKAGES: &str = "packages";
const FEATURES: &str = "features";
const KERNEL: &str = "kernel";
const CACHES: &str = "caches";

/// Binary caches by address, each with the public keys that sign it.
pub type Caches = BTreeMap<String, BTreeSet<String>>;

/// The arguments that make one run of a Nix command use the caches.
#[must_use]
pub fn cache_options(caches: &Caches) -> Vec<String> {
    if caches.is_empty() {
        return Vec::new();
    }
    let addresses: Vec<&str> = caches.keys().map(String::as_str).collect();
    let keys: Vec<&str> = caches.values().flatten().map(String::as_str).collect();
    [
        ("extra-substituters", addresses),
        ("extra-trusted-public-keys", keys),
    ]
    .into_iter()
    .flat_map(|(name, values)| ["--option".to_owned(), name.to_owned(), values.join(" ")])
    .collect()
}

/// The third-party repositories a system uses, by name: the `sources` module.
///
/// The module holds data alone. The loader beside it turns the data into
/// packages, imported modules, options and binary caches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources(BTreeMap<String, Source>);

/// One repository: a flake, a binary cache, or both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub flake: Option<Flake>,
    pub caches: Caches,
}

/// What a system takes from a flake, and the revision it takes it from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flake {
    pub kind: FlakeKind,
    pub reference: FlakeRef,
    pub locked: LockedRef,
    /// Whether system updates leave the revision alone.
    pub held: bool,
    pub packages: BTreeSet<String>,
    /// Imported NixOS modules, each with the options that are switched on.
    pub features: BTreeMap<String, BTreeSet<String>>,
    /// The kernel package set the system boots instead of its own.
    pub kernel: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlakeKind {
    /// Packages under `packages`, modules under `nixosModules`.
    #[default]
    Plain,
    /// The Nix User Repository: packages by owner, built with the system's nixpkgs.
    Nur,
}

impl Flake {
    #[must_use]
    pub fn new(kind: FlakeKind, reference: FlakeRef, locked: LockedRef) -> Self {
        Self {
            kind,
            reference,
            locked,
            held: false,
            packages: BTreeSet::new(),
            features: BTreeMap::new(),
            kernel: None,
        }
    }

    /// The same revision with nothing taken from it.
    #[must_use]
    pub fn idled(&self) -> Self {
        Self::new(self.kind, self.reference.clone(), self.locked.clone())
    }

    /// Whether the system takes nothing from the flake.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.packages.is_empty() && self.features.is_empty() && self.kernel.is_none()
    }
}

impl Sources {
    pub fn read(document: &Document) -> Result<Self> {
        let names: BTreeSet<String> = document
            .paths()?
            .iter()
            .map(|path| path.head().to_owned())
            .collect();
        names
            .into_iter()
            .map(|name| {
                let source = Reading {
                    document,
                    name: &name,
                }
                .source()?;
                Ok((name, source))
            })
            .collect::<Result<_>>()
            .map(Self)
    }

    pub fn document(&self) -> Result<Document> {
        let body = self.0.iter().fold(Set::new(), |body, (name, source)| {
            body.bind([name], written(source))
        });
        Ok(Module::Sources.document(body)?)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Source> {
        self.0.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Source> {
        self.0.get_mut(name)
    }

    pub fn insert(&mut self, name: impl Into<String>, source: Source) {
        self.0.insert(name.into(), source);
    }

    pub fn remove(&mut self, name: &str) -> Option<Source> {
        self.0.remove(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Source)> {
        self.0.iter().map(|(name, source)| (name.as_str(), source))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut Source)> {
        self.0
            .iter_mut()
            .map(|(name, source)| (name.as_str(), source))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every binary cache of every repository.
    #[must_use]
    pub fn caches(&self) -> Caches {
        let mut caches = Caches::new();
        for (address, keys) in self.0.values().flat_map(|source| &source.caches) {
            caches
                .entry(address.clone())
                .or_default()
                .extend(keys.iter().cloned());
        }
        caches
    }
}

impl FromIterator<(String, Source)> for Sources {
    fn from_iter<I: IntoIterator<Item = (String, Source)>>(sources: I) -> Self {
        Self(sources.into_iter().collect())
    }
}

struct Reading<'a> {
    document: &'a Document,
    name: &'a str,
}

impl Reading<'_> {
    fn source(&self) -> Result<Source> {
        let flake = match (self.get::<String>(FLAKE)?, self.get::<String>(LOCKED)?) {
            (Some(reference), Some(locked)) => Some(Flake {
                kind: match self.get::<bool>(NUR)?.unwrap_or_default() {
                    true => FlakeKind::Nur,
                    false => FlakeKind::Plain,
                },
                reference: FlakeRef::parse(&reference)?,
                locked: LockedRef::parse(&locked)?,
                held: self.get::<bool>(HELD)?.unwrap_or_default(),
                packages: self
                    .get::<Vec<String>>(PACKAGES)?
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                features: self.lists(FEATURES)?,
                kernel: self.get::<String>(KERNEL)?,
            }),
            (None, None) => None,
            (Some(_), None) => return Err(self.mismatch(LOCKED)),
            (None, Some(_)) => return Err(self.mismatch(FLAKE)),
        };
        Ok(Source {
            flake,
            caches: self.lists(CACHES)?,
        })
    }

    fn get<T: FromNix>(&self, field: &str) -> Result<Option<T>> {
        Ok(self.document.get([self.name, field])?)
    }

    fn lists(&self, field: &str) -> Result<BTreeMap<String, BTreeSet<String>>> {
        let Some(set) = self.get::<Set>(field)? else {
            return Ok(BTreeMap::new());
        };
        let mut lists = BTreeMap::new();
        for entry in set.entries() {
            let Entry::Binding { path, value } = entry else {
                return Err(self.mismatch(field));
            };
            let ([key], Some(items)) = (path.segments(), Vec::<String>::from_nix(value.clone()))
            else {
                return Err(self.mismatch(field));
            };
            lists.insert(key.clone(), items.into_iter().collect());
        }
        Ok(lists)
    }

    fn mismatch(&self, field: &str) -> Error {
        let refused = |path| rikka_nix_edit::Error::Mismatch {
            path,
            expected: "what Packages writes",
        };
        AttrPath::new([self.name, field]).map_or_else(Error::from, |path| refused(path).into())
    }
}

fn written(source: &Source) -> Set {
    let mut set = Set::new();
    if let Some(flake) = &source.flake {
        set = set
            .bind(FLAKE, flake.reference.as_str())
            .bind(LOCKED, flake.locked.as_str());
        if flake.kind == FlakeKind::Nur {
            set = set.bind(NUR, true);
        }
        if flake.held {
            set = set.bind(HELD, true);
        }
        if !flake.packages.is_empty() {
            set = set.bind(PACKAGES, Expr::list(&flake.packages));
        }
        if !flake.features.is_empty() {
            set = set.bind(FEATURES, listed(&flake.features));
        }
        if let Some(kernel) = &flake.kernel {
            set = set.bind(KERNEL, kernel);
        }
    }
    if !source.caches.is_empty() {
        set = set.bind(CACHES, listed(&source.caches));
    }
    set
}

fn listed(lists: &BTreeMap<String, BTreeSet<String>>) -> Set {
    lists.iter().fold(Set::new(), |set, (key, items)| {
        set.bind([key], Expr::list(items))
    })
}
