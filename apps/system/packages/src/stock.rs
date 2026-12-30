use std::sync::Arc;

use nix_sources::Shelf;
use nixpkgs_search::{Catalog, Entry, Id, Package, Rank};

use crate::package_id::PackageId;

#[derive(Debug)]
enum Rack {
    Nixpkgs(Arc<Catalog>),
    Source { name: Arc<str>, shelf: Arc<Shelf> },
}

impl Rack {
    fn catalog(&self) -> &Catalog {
        match self {
            Self::Nixpkgs(catalog) => catalog,
            Self::Source { shelf, .. } => &shelf.catalog,
        }
    }

    fn source(&self) -> Option<&Arc<str>> {
        match self {
            Self::Nixpkgs(_) => None,
            Self::Source { name, .. } => Some(name),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Item {
    rack: usize,
    id: Id,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Stock(Arc<Vec<Rack>>);

impl Stock {
    pub(crate) fn new(
        nixpkgs: Arc<Catalog>,
        shelves: impl IntoIterator<Item = (Arc<str>, Arc<Shelf>)>,
    ) -> Self {
        let sources = shelves
            .into_iter()
            .map(|(name, shelf)| Rack::Source { name, shelf });
        Self(Arc::new(
            std::iter::once(Rack::Nixpkgs(nixpkgs))
                .chain(sources)
                .collect(),
        ))
    }

    pub(crate) fn is_made_of(
        &self,
        nixpkgs: &Arc<Catalog>,
        shelves: &[(Arc<str>, Arc<Shelf>)],
    ) -> bool {
        let mut racks = self.0.iter();
        let begins = matches!(
            racks.next(),
            Some(Rack::Nixpkgs(catalog)) if Arc::ptr_eq(catalog, nixpkgs)
        );
        begins
            && racks.len() == shelves.len()
            && racks.zip(shelves).all(|(rack, (wanted, stocked))| {
                matches!(
                    rack,
                    Rack::Source { name, shelf } if name == wanted && Arc::ptr_eq(shelf, stocked)
                )
            })
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn find(&self, package: &PackageId) -> Option<Item> {
        self.racks(package.source.as_ref())
            .filter(|(_, rack)| rack.source() == package.source.as_ref())
            .find_map(|(at, rack)| {
                let id = rack.catalog().find(&package.attribute)?;
                Some(Item { rack: at, id })
            })
    }

    pub(crate) fn entry(&self, item: Item) -> (Option<&Arc<str>>, Entry<'_>) {
        let rack = &self.0[item.rack];
        (rack.source(), rack.catalog().entry(item.id))
    }

    pub(crate) fn package(&self, item: Item) -> nixpkgs_search::Result<Package> {
        Ok(self.0[item.rack].catalog().package(item.id)?)
    }

    pub(crate) fn everything(&self, scope: Option<&Arc<str>>) -> Vec<Item> {
        self.racks(scope)
            .flat_map(|(at, rack)| rack.catalog().ids().map(move |id| Item { rack: at, id }))
            .collect()
    }

    pub(crate) fn search(&self, text: &str, scope: Option<&Arc<str>>) -> Vec<Item> {
        let mut found: Vec<(Rank, Item)> = self
            .racks(scope)
            .flat_map(|(at, rack)| {
                let ranked = rack.catalog().search(text);
                ranked
                    .into_iter()
                    .map(move |(rank, id)| (rank, Item { rack: at, id }))
            })
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, item)| item).collect()
    }

    fn racks(&self, scope: Option<&Arc<str>>) -> impl Iterator<Item = (usize, &Rack)> {
        self.0
            .iter()
            .enumerate()
            .filter(move |(_, rack)| scope.is_none() || rack.source() == scope)
    }
}
