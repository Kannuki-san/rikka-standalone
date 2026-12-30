mod adding;
mod card;
mod detail;
mod features;
mod page;

use std::collections::BTreeMap;
use std::sync::Arc;

use nix_sources::{Address, Library, Listed, Outline, Recommended, Shelf, Shelves, StagedSources};
use rikka_app::prelude::*;
use rikka_nix::{Caches, FlakeRef, LockedRef};

pub(crate) use self::detail::view as detail;
pub(crate) use self::page::view as page;

use crate::cancel_guard::CancelGuard;

#[derive(Debug)]
pub(crate) enum Reading {
    Underway {
        locked: LockedRef,
        #[expect(dead_code, reason = "dropping the guard stops the read")]
        guard: CancelGuard,
    },
    Ready(Arc<Shelf>),
    Failed {
        locked: LockedRef,
        reason: String,
    },
}

impl Reading {
    pub(crate) fn locked(&self) -> &LockedRef {
        match self {
            Self::Underway { locked, .. } | Self::Failed { locked, .. } => locked,
            Self::Ready(shelf) => &shelf.locked,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Offer {
    pub(crate) name: String,
    pub(crate) address: Address,
    pub(crate) shelf: Option<Arc<Shelf>>,
    pub(crate) caches: Caches,
    pub(crate) trusted: bool,
}

#[derive(Debug, Default)]
pub(crate) enum Adding {
    #[default]
    Idle,
    Looking(String),
    Asking(Offer),
    Failed(String),
}

#[derive(Debug, Default)]
pub(crate) enum Found {
    #[default]
    Nothing,
    Searching,
    Listed(Vec<Listed>),
    Failed(String),
}

#[derive(Debug)]
pub(crate) struct Repositories {
    pub(crate) shelves: Option<Shelves>,
    pub(crate) library: Option<Library>,
    pub(crate) saving: bool,
    pub(crate) unsaved: bool,
    pub(crate) readings: BTreeMap<String, Reading>,
    pub(crate) entry: TextDocument,
    pub(crate) adding: Adding,
    pub(crate) looking: CancelGuard,
    pub(crate) found: Found,
    pub(crate) searching: CancelGuard,
    pub(crate) selected: Option<String>,
    pub(crate) filter: TextDocument,
    pub(crate) refreshing: CancelGuard,
    pub(crate) refreshed: bool,
}

impl Repositories {
    pub(crate) fn new() -> Self {
        Self {
            shelves: None,
            library: None,
            saving: false,
            unsaved: false,
            readings: BTreeMap::new(),
            entry: TextDocument::new(""),
            adding: Adding::default(),
            looking: CancelGuard::default(),
            found: Found::default(),
            searching: CancelGuard::default(),
            selected: None,
            filter: TextDocument::new(""),
            refreshing: CancelGuard::default(),
            refreshed: false,
        }
    }

    pub(crate) fn shelf(&self, name: &str) -> Option<&Arc<Shelf>> {
        match self.readings.get(name)? {
            Reading::Ready(shelf) => Some(shelf),
            Reading::Underway { .. } | Reading::Failed { .. } => None,
        }
    }

    pub(crate) fn ready(&self) -> impl Iterator<Item = (Arc<str>, Arc<Shelf>)> {
        self.readings
            .iter()
            .filter_map(|(name, reading)| match reading {
                Reading::Ready(shelf) => Some((Arc::from(name.as_str()), Arc::clone(shelf))),
                Reading::Underway { .. } | Reading::Failed { .. } => None,
            })
    }
}

pub(crate) fn title(sources: &StagedSources, name: &str) -> String {
    sources
        .flake(name)
        .and_then(|flake| Recommended::of(&flake.reference))
        .map_or(name, |entry| entry.title)
        .to_owned()
}

pub(crate) fn recommended_about(name: &str) -> Option<Label> {
    let key = format!("packages.recommended.{name}");
    rikka_i18n::translate(&key).map(|_| tr!(&key))
}

pub(crate) fn offered_caches(
    reference: &FlakeRef,
    outline: Option<&Outline>,
    trusted: &Caches,
) -> Caches {
    let mut caches = Recommended::of(reference)
        .map(Recommended::caches)
        .unwrap_or_default();
    let asked = outline.into_iter().flat_map(|outline| &outline.caches);
    for (address, keys) in asked.chain(trusted) {
        caches
            .entry(address.clone())
            .or_insert_with(|| keys.clone());
    }
    caches
}
