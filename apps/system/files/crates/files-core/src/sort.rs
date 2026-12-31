use std::cmp::Ordering;

use rikka_format::natural_cmp;
use serde::{Deserialize, Serialize};

use crate::entry::Entry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Kind,
    Size,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortOrder {
    #[default]
    Ascending,
    Descending,
}

impl SortOrder {
    #[must_use]
    pub fn reversed(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    fn apply(self, ordering: Ordering) -> Ordering {
        match self {
            Self::Ascending => ordering,
            Self::Descending => ordering.reverse(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Sorting {
    pub key: SortKey,
    pub order: SortOrder,
    pub folders_first: bool,
}

impl Sorting {
    #[must_use]
    pub fn new() -> Self {
        Self {
            key: SortKey::Name,
            order: SortOrder::Ascending,
            folders_first: true,
        }
    }

    #[must_use]
    pub fn toggled(self, key: SortKey) -> Self {
        if self.key == key {
            return Self {
                order: self.order.reversed(),
                ..self
            };
        }
        let order = match key {
            SortKey::Name | SortKey::Kind => SortOrder::Ascending,
            SortKey::Modified | SortKey::Size => SortOrder::Descending,
        };
        Self { key, order, ..self }
    }

    pub fn apply(self, entries: &mut [Entry]) {
        entries.sort_by(|one, other| self.cmp(one, other));
    }

    /// Where each of `entries` belongs, for lists that are kept beside them.
    #[must_use]
    pub fn arrange(self, entries: &[Entry]) -> Arrangement {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|&one, &other| self.cmp(&entries[one], &entries[other]));
        Arrangement {
            order,
            before: entries.len(),
        }
    }

    #[must_use]
    pub fn cmp(self, one: &Entry, other: &Entry) -> Ordering {
        if self.folders_first {
            let grouped = other.is_directory().cmp(&one.is_directory());
            if grouped != Ordering::Equal {
                return grouped;
            }
        }
        let by_key = match self.key {
            SortKey::Name => Ordering::Equal,
            SortKey::Modified => one.modified.cmp(&other.modified),
            SortKey::Size => one.size.cmp(&other.size),
            SortKey::Kind => (one.family() as u8)
                .cmp(&(other.family() as u8))
                .then_with(|| one.mime.cmp(&other.mime)),
        };
        self.order
            .apply(by_key.then_with(|| natural_cmp(&one.name, &other.name)))
    }
}

/// Which items of a list stay, and in which order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrangement {
    order: Vec<usize>,
    before: usize,
}

impl Arrangement {
    /// Keeps the items `keeps` answers for, in the order they stand in.
    #[must_use]
    pub fn keeping(count: usize, keeps: impl Fn(usize) -> bool) -> Self {
        Self {
            order: (0..count).filter(|&index| keeps(index)).collect(),
            before: count,
        }
    }

    #[must_use]
    pub fn is_unchanged(&self) -> bool {
        self.order.len() == self.before && self.order.is_sorted()
    }

    /// Where each earlier item stands now, if it stayed.
    #[must_use]
    pub fn places(&self) -> Vec<Option<usize>> {
        let mut places = vec![None; self.before];
        for (now, &before) in self.order.iter().enumerate() {
            places[before] = Some(now);
        }
        places
    }

    #[must_use]
    pub fn apply<T>(&self, items: Vec<T>) -> Vec<T> {
        let mut items: Vec<Option<T>> = items.into_iter().map(Some).collect();
        self.order
            .iter()
            .filter_map(|&before| items.get_mut(before)?.take())
            .collect()
    }
}

impl Default for Sorting {
    fn default() -> Self {
        Self::new()
    }
}
