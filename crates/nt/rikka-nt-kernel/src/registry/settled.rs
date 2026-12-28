use rikka_nt_files::MappedFile;
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io;
use std::path::Path;

use rikka_nt_hive::changes::{MARKS, Marks, NAME};
use rikka_nt_hive::{Hive, Tree, TreeValue, folded};
use rikka_nt_shared::Private;

use super::journal::{self, Change};
use super::{Contents, KeyValue, SharedHive};
use crate::shared_data::system_time;

const BINARY: u32 = 3;
const JOURNAL_LIMIT: usize = 0x4_0000;

#[derive(Clone, Debug)]
pub(super) struct Layer {
    hive: SharedHive,
    offset: u32,
    pub(super) marks: Marks,
}

impl Layer {
    fn new(hive: SharedHive, offset: u32) -> rikka_nt_hive::Result<Self> {
        let marks = Marks::of(&hive.key(offset)?)?;
        Ok(Self {
            hive,
            offset,
            marks,
        })
    }

    pub(super) fn key(&self) -> rikka_nt_hive::Result<rikka_nt_hive::Key<'_>> {
        self.hive.key(self.offset)
    }

    pub(super) fn below(&self, name: &str) -> rikka_nt_hive::Result<Option<Self>> {
        let Some(found) = self.key()?.subkey(name)? else {
            return Ok(None);
        };
        Self::new(self.hive.clone(), found.offset()).map(Some)
    }

    pub(super) fn values(&self) -> rikka_nt_hive::Result<Vec<KeyValue>> {
        let values = self.key()?.values()?.into_iter();
        Ok(values
            .filter(|value| value.name != MARKS)
            .map(|value| KeyValue {
                name: value.name,
                kind: value.kind,
                data: value.data.into_owned(),
            })
            .collect())
    }

    pub(super) fn decides(&self, folded_name: &str) -> bool {
        self.marks.is_new
            || self.marks.values.contains(folded_name)
            || self
                .key()
                .and_then(|key| key.value(folded_name))
                .is_ok_and(|value| value.is_some())
    }
}

pub(super) fn load(folder: &Path) -> io::Result<Option<Layer>> {
    let file = match File::open(folder.join(NAME)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let damaged = |error| io::Error::new(io::ErrorKind::InvalidData, error);
    let hive = Hive::new(Contents::Mapped(MappedFile::new(&file)?)).map_err(damaged)?;
    let root = hive.root().map_err(damaged)?.offset();
    Layer::new(hive.into(), root).map(Some).map_err(damaged)
}

#[derive(Debug, Default)]
struct Node {
    name: String,
    class: String,
    marks: Marks,
    values: BTreeMap<String, (usize, KeyValue)>,
    subkeys: BTreeMap<String, Self>,
}

impl Node {
    fn read(layer: &Layer) -> rikka_nt_hive::Result<Self> {
        let key = layer.key()?;
        let mut subkeys = BTreeMap::new();
        for below in key.subkeys()? {
            let node = Self::read(&Layer::new(layer.hive.clone(), below.offset())?)?;
            subkeys.insert(folded(&node.name), node);
        }
        let values = layer.values()?.into_iter().enumerate();
        Ok(Self {
            name: key.name()?,
            class: key.class()?.unwrap_or_default(),
            marks: layer.marks.clone(),
            values: values
                .map(|(order, value)| (folded(&value.name), (order, value)))
                .collect(),
            subkeys,
        })
    }

    fn at(&mut self, path: &str) -> &mut Self {
        let names = path.split('\\').filter(|name| !name.is_empty()).skip(1);
        names.fold(self, |node, name| {
            let name_folded = folded(name);
            let was_deleted = node.marks.subkeys.remove(&name_folded);
            node.subkeys.entry(name_folded).or_insert_with(|| Self {
                name: name.to_owned(),
                marks: Marks {
                    is_new: was_deleted,
                    ..Marks::default()
                },
                ..Self::default()
            })
        })
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::CreateKey { path, class, .. } => {
                let node = self.at(&path);
                if !class.is_empty() {
                    node.class = class;
                }
            }
            Change::DeleteKey { path } => {
                if let Some((above, name)) = path.rsplit_once('\\') {
                    let above = self.at(above);
                    above.subkeys.remove(&folded(name));
                    above.marks.subkeys.insert(folded(name));
                }
            }
            Change::SetValue {
                path,
                name,
                kind,
                data,
            } => {
                let node = self.at(&path);
                let name_folded = folded(&name);
                node.marks.values.remove(&name_folded);
                let next = node.values.values().map(|(order, _)| order + 1).max();
                let known = node.values.get(&name_folded).map(|(order, _)| *order);
                let order = known.or(next).unwrap_or_default();
                let value = KeyValue { name, kind, data };
                node.values.insert(name_folded, (order, value));
            }
            Change::DeleteValue { path, name } => {
                let node = self.at(&path);
                let name = folded(&name);
                node.values.remove(&name);
                node.marks.values.insert(name);
            }
            Change::SetSecurity { path, descriptor } => {
                self.at(&path).marks.security = Some(descriptor);
            }
        }
    }

    fn into_tree(self, written: u64) -> Tree {
        let marks = self.marks.encode().map(|data| TreeValue {
            name: MARKS.to_owned(),
            kind: BINARY,
            data,
        });
        let mut values = self.values.into_values().collect::<Vec<_>>();
        values.sort_by_key(|(order, _)| *order);
        let values = values.into_iter().map(|(_, value)| TreeValue {
            name: value.name,
            kind: value.kind,
            data: value.data,
        });
        let subkeys = self.subkeys.into_values();
        Tree {
            name: self.name,
            class: (!self.class.is_empty()).then_some(self.class),
            written,
            values: marks.into_iter().chain(values).collect(),
            subkeys: subkeys.map(|node| node.into_tree(written)).collect(),
        }
    }
}

fn compacted(changes: Vec<Change>) -> Vec<Change> {
    let volatile = changes
        .iter()
        .filter_map(|change| match change {
            Change::CreateKey {
                path,
                is_volatile: true,
                ..
            } => Some(folded(path)),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let is_volatile = |path: &str| {
        let ends = path.match_indices('\\').map(|(end, _)| &path[..end]);
        !volatile.is_empty()
            && ends
                .chain(std::iter::once(path))
                .any(|key| volatile.contains(key))
    };
    let mut decided = HashSet::new();
    let mut secured = HashSet::new();
    let mut kept = changes
        .into_iter()
        .rev()
        .filter(|change| {
            let path = folded(change.path());
            if is_volatile(&path) {
                return false;
            }
            match change {
                Change::SetValue { name, .. } | Change::DeleteValue { name, .. } => {
                    decided.insert((path, folded(name)))
                }
                Change::SetSecurity { .. } => secured.insert(path),
                Change::CreateKey { .. } | Change::DeleteKey { .. } => true,
            }
        })
        .collect::<Vec<_>>();
    kept.reverse();
    kept
}

pub(super) fn settle(folder: &Path) -> io::Result<()> {
    let _private = Private::enter();
    let Some(changes) = journal::read(folder)? else {
        let _ = std::fs::remove_file(folder.join(NAME));
        return journal::write(folder, &[]);
    };
    if changes.is_empty() {
        return Ok(());
    }
    let changes = compacted(changes);
    if changes
        .iter()
        .map(|change| change.encode().len())
        .sum::<usize>()
        < JOURNAL_LIMIT
    {
        return journal::write(folder, &changes);
    }
    let known = load(folder)?.as_ref().map(Node::read);
    let mut root = known
        .transpose()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
        .unwrap_or_default();
    for change in changes {
        root.apply(change);
    }
    let fresh = folder.join("registry.changes.new");
    std::fs::write(&fresh, root.into_tree(system_time() as u64).to_bytes())?;
    File::open(&fresh)?.sync_data()?;
    std::fs::rename(fresh, folder.join(NAME))?;
    journal::write(folder, &[])
}
