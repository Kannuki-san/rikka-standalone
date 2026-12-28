use std::path::Path;

use rikka_nt_abi::NtStatus;
use rikka_nt_hive::folded;

use super::attributes::Attributes;
use crate::folder_names::FolderNames;
use crate::session::Session;

const WILDCARDS: [char; 5] = ['*', '?', DOS_STAR, DOS_QUESTION, DOS_DOT];
const DOS_STAR: char = '<';
const DOS_QUESTION: char = '>';
const DOS_DOT: char = '"';

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) attributes: Attributes,
}

#[derive(Debug)]
pub(crate) struct Listing {
    entries: Vec<Entry>,
    next: usize,
}

fn matches(pattern: &[char], name: &[char]) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return name.is_empty();
    };
    match first {
        '*' => (0..=name.len()).any(|skipped| matches(rest, &name[skipped..])),
        DOS_STAR => {
            let last_dot = name.iter().rposition(|&letter| letter == '.');
            let limit = last_dot.map_or(name.len(), |at| at + 1);
            (0..=limit).any(|skipped| matches(rest, &name[skipped..]))
        }
        DOS_QUESTION => match name.split_first() {
            None => matches(rest, name),
            Some(('.', _)) => matches(rest, name),
            Some((_, name)) => matches(rest, name),
        },
        DOS_DOT if name.is_empty() => matches(rest, name),
        DOS_DOT => name[0] == '.' && matches(rest, &name[1..]),
        '?' => !name.is_empty() && matches(rest, &name[1..]),
        letter => name.first() == Some(&letter) && matches(rest, &name[1..]),
    }
}

fn letters(name: &str) -> Vec<char> {
    folded(name).chars().collect()
}

impl Listing {
    pub(crate) fn search(
        folder: &Path,
        pattern: &str,
        names: &FolderNames,
    ) -> Result<Self, NtStatus> {
        if !pattern.is_empty() && !pattern.contains(WILDCARDS) && ![".", ".."].contains(&pattern) {
            return Self::only(folder, pattern, names);
        }
        let pattern = letters(if pattern.is_empty() { "*" } else { pattern });
        let takes_all = pattern == ['*'];
        let mut entries = Vec::new();
        for (name, path) in [(".", folder), ("..", folder.parent().unwrap_or(folder))] {
            if takes_all || matches(&pattern, &letters(name)) {
                entries.push(Entry {
                    name: name.to_owned(),
                    attributes: Attributes::of_target(path)?,
                });
            }
        }
        let layers = Session::current().volume.layers();
        let found = layers.entries(folder);
        let mut short = None;
        for entry in found.map_err(|_| NtStatus::ACCESS_DENIED)? {
            let Ok(name) = entry.name.into_string() else {
                continue;
            };
            let mut has_match = || {
                let short = short.get_or_insert_with(|| names.all_short_names(layers, folder));
                let short = short.get(&name);
                short.is_some_and(|short| matches(&pattern, &letters(short)))
            };
            if (takes_all || matches(&pattern, &letters(&name)) || has_match())
                && let Ok(attributes) = Attributes::of_place(&folder.join(&name), &entry.place)
            {
                entries.push(Entry { name, attributes });
            }
        }
        entries[..].sort_by_cached_key(|entry| {
            let rank = match entry.name.as_str() {
                "." => 0,
                ".." => 1,
                _ => 2,
            };
            (rank, folded(&entry.name))
        });
        Ok(Self { entries, next: 0 })
    }

    fn only(folder: &Path, name: &str, names: &FolderNames) -> Result<Self, NtStatus> {
        let found = names
            .find(Session::current().volume.layers(), folder, name)
            .map_err(|_| NtStatus::ACCESS_DENIED)?;
        let entry = found.and_then(|path| {
            Some(Entry {
                name: path.file_name()?.to_str()?.to_owned(),
                attributes: Attributes::of_path(&path).ok()?,
            })
        });
        Ok(Self {
            entries: entry.into_iter().collect(),
            next: 0,
        })
    }

    pub(crate) fn is_long(&self) -> bool {
        const FEW: usize = 4;
        self.entries.len() > FEW
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn peek(&self) -> Option<&Entry> {
        self.entries.get(self.next)
    }

    pub(crate) fn advance(&mut self) {
        self.next += 1;
    }

    pub(crate) fn restart(&mut self) {
        self.next = 0;
    }
}
