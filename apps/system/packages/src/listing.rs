use std::collections::HashMap;
use std::sync::Arc;

use nixpkgs_search::Package;
use rikka_ui::hash_of;

use crate::mark::Mark;
use crate::package_id::PackageId;
use crate::stock::{Item, Stock};

const DEFAULT: &str = "default";

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    Stocked(Item),
    Described(Arc<Package>),
    Unknown(Arc<PackageId>),
}

pub(crate) type Rows = Arc<Vec<Row>>;

type MarksBySource = HashMap<Option<Arc<str>>, HashMap<String, Mark>>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Marks(Arc<MarksBySource>);

impl Marks {
    fn get(&self, source: Option<&Arc<str>>, attribute: &str) -> Mark {
        self.0
            .get(&source.cloned())
            .and_then(|marks| marks.get(attribute))
            .copied()
            .unwrap_or_default()
    }
}

impl FromIterator<(PackageId, Mark)> for Marks {
    fn from_iter<I: IntoIterator<Item = (PackageId, Mark)>>(marks: I) -> Self {
        let mut by_source = MarksBySource::new();
        for (package, mark) in marks {
            by_source
                .entry(package.source)
                .or_default()
                .insert(package.attribute, mark);
        }
        Self(Arc::new(by_source))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Line<'a> {
    pub(crate) source: Option<&'a Arc<str>>,
    pub(crate) attribute: &'a str,
    pub(crate) title: &'a str,
    pub(crate) version: &'a str,
    pub(crate) description: &'a str,
    pub(crate) unfree: bool,
    pub(crate) mark: Mark,
}

impl Line<'_> {
    pub(crate) fn package_id(&self) -> PackageId {
        PackageId {
            source: self.source.cloned(),
            attribute: self.attribute.to_owned(),
        }
    }

    pub(crate) fn identity(&self) -> u64 {
        match self.source {
            Some(source) => hash_of((source, self.attribute)),
            None => hash_of(self.attribute),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Listing {
    stock: Stock,
    rows: Rows,
    marks: Marks,
}

impl Listing {
    pub(crate) fn new(stock: Stock, rows: Rows, marks: Marks) -> Self {
        Self { stock, rows, marks }
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(crate) fn has_same_rows(&self, other: &Listing) -> bool {
        self.stock.is_same(&other.stock)
            && (Arc::ptr_eq(&self.rows, &other.rows) || self.rows == other.rows)
    }

    pub(crate) fn position(&self, package: &PackageId) -> Option<usize> {
        if let Some(item) = self.stock.find(package) {
            let row = Row::Stocked(item);
            return self.rows.iter().position(|candidate| *candidate == row);
        }
        (0..self.len()).find(|&at| {
            self.line(at).is_some_and(|line| {
                line.source == package.source.as_ref() && line.attribute == package.attribute
            })
        })
    }

    pub(crate) fn line(&self, at: usize) -> Option<Line<'_>> {
        let line = match self.rows.get(at)? {
            Row::Stocked(item) => {
                let (source, entry) = self.stock.entry(*item);
                Line {
                    source,
                    attribute: entry.attribute,
                    title: match entry.attribute == DEFAULT && !entry.name.is_empty() {
                        true => entry.name,
                        false => entry.attribute,
                    },
                    version: entry.version,
                    description: entry.description,
                    unfree: entry.unfree,
                    mark: Mark::default(),
                }
            }
            Row::Described(package) => Line {
                source: None,
                attribute: &package.attribute,
                title: &package.attribute,
                version: &package.version,
                description: &package.description,
                unfree: package.unfree,
                mark: Mark::default(),
            },
            Row::Unknown(package) => Line {
                source: package.source.as_ref(),
                attribute: &package.attribute,
                title: &package.attribute,
                version: "",
                description: "",
                unfree: false,
                mark: Mark::default(),
            },
        };
        Some(Line {
            mark: self.marks.get(line.source, line.attribute),
            ..line
        })
    }

    pub(crate) fn package(&self, at: usize) -> nixpkgs_search::Result<Option<Arc<Package>>> {
        match self.rows.get(at) {
            Some(Row::Stocked(item)) => Ok(Some(Arc::new(self.stock.package(*item)?))),
            Some(Row::Described(package)) => Ok(Some(Arc::clone(package))),
            Some(Row::Unknown(_)) | None => Ok(None),
        }
    }
}
