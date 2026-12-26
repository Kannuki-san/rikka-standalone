use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_nt_hive::folded;
use rikka_nt_names::{ShortNames, is_short, may_begin_alike, short_name};
use rikka_nt_shared::{Mutex, Private};

use rikka_nt_layers::Layers;

pub(crate) type Identity = (u64, u64);

#[derive(Debug)]
struct Known {
    changed: (i64, i64),
    names: HashMap<String, String>,
    given: ShortNames,
    short: Option<Arc<HashMap<String, String>>>,
    used: u64,
}

const OLDEST: [&str; 3] = ["Program Files", "Program Files (x86)", "ProgramData"];

fn order(alike: &mut [&str], folder: &Path) {
    if alike.len() < 2 {
        return;
    }
    alike.sort_by_cached_key(|name| {
        let rank = OLDEST.iter().position(|oldest| oldest == name);
        let made = fs::symlink_metadata(folder.join(name))
            .and_then(|metadata| metadata.created())
            .ok();
        (rank.unwrap_or(OLDEST.len()), made, *name)
    });
}

impl Known {
    fn find(&mut self, folder: &Path, wanted: &str) -> Option<&String> {
        if self.names.contains_key(wanted) || !wanted.contains('~') || !is_short(wanted) {
            return self.names.get(wanted);
        }
        if self.given.owner(wanted).is_none() {
            let could_be = |name: &str| may_begin_alike(name, wanted) || !name.is_ascii();
            self.give(folder, could_be);
        }
        self.given.owner(wanted)
    }

    fn give(&mut self, folder: &Path, is_wanted: impl Fn(&str) -> bool) {
        let mut groups: HashMap<String, Vec<&str>> = HashMap::new();
        let nameless = self
            .names
            .values()
            .filter(|name| is_wanted(name) && !is_short(name) && self.given.of(name).is_none());
        for name in nameless {
            groups.entry(short_name(name, 1)).or_default().push(name);
        }
        for mut alike in groups.into_values() {
            order(&mut alike, folder);
            self.given
                .give(&alike, |short| self.names.contains_key(short));
        }
    }

    fn all_short_names(&mut self, folder: &Path) -> Arc<HashMap<String, String>> {
        if let Some(short) = &self.short {
            return short.clone();
        }
        self.give(folder, |_| true);
        let short = Arc::new(self.given.all().clone());
        self.short = Some(short.clone());
        short
    }

    fn short_name(&mut self, folder: &Path, name: &str) -> Option<String> {
        if self.given.of(name).is_none() {
            self.give(folder, |other| may_begin_alike(name, other));
        }
        self.given.of(name).cloned()
    }
}

#[derive(Debug, Default)]
pub(crate) struct FolderNames(Mutex<Folders>);

#[derive(Debug, Default)]
struct Folders {
    known: HashMap<Identity, Known>,
    asked: u64,
}

impl Folders {
    fn get(&mut self, folder: Identity) -> Option<&mut Known> {
        self.asked += 1;
        let known = self.known.get_mut(&folder)?;
        known.used = self.asked;
        Some(known)
    }

    fn add(&mut self, folder: Identity, mut read: Known) -> &mut Known {
        if let Some(before) = self.known.remove(&folder) {
            read.given = before.given;
            read.given
                .retain(|name| read.names.get(&folded(name)).is_some_and(|now| now == name));
        }
        self.make_room();
        self.asked += 1;
        read.used = self.asked;
        self.known.entry(folder).or_insert(read)
    }

    fn make_room(&mut self) {
        const MOST: usize = 1024;
        if self.known.len() < MOST {
            return;
        }
        let mut used: Vec<u64> = self.known.values().map(|known| known.used).collect();
        let (_, middle, _) = used.select_nth_unstable(MOST / 2);
        let middle = *middle;
        self.known.retain(|_, known| known.used > middle);
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Change {
    Added,
    Removed,
}

#[derive(Debug)]
pub(crate) struct NoFolder;

impl FolderNames {
    pub(crate) fn find(
        &self,
        layers: &Layers,
        folder: &Path,
        wanted: &str,
    ) -> Result<Option<PathBuf>, NoFolder> {
        let _shared = Private::leave();
        let metadata = fs::metadata(layers.actual(folder)).map_err(|_| NoFolder)?;
        let identity = (metadata.dev(), metadata.ino());
        let changed = (metadata.mtime(), metadata.mtime_nsec());
        let wanted = folded(wanted);
        if let Some(known) = self.0.lock().get(identity)
            && known.changed == changed
        {
            return Ok(known.find(folder, &wanted).map(|name| folder.join(name)));
        }
        let entries = layers.entries(folder).map_err(|_| NoFolder)?;
        let names: HashMap<String, String> = entries
            .into_iter()
            .filter_map(|entry| entry.name.into_string().ok())
            .map(|name| (folded(&name), name))
            .collect();
        let read = Known {
            changed,
            names,
            given: ShortNames::default(),
            short: None,
            used: 0,
        };
        let mut folders = self.0.lock();
        let known = folders.add(identity, read);
        Ok(known.find(folder, &wanted).map(|name| folder.join(name)))
    }

    pub(crate) fn short_name(&self, layers: &Layers, folder: &Path, name: &str) -> Option<String> {
        if is_short(name) || [".", ".."].contains(&name) {
            return None;
        }
        let _shared = Private::leave();
        self.find(layers, folder, name).ok()?;
        let metadata = fs::metadata(layers.actual(folder)).ok()?;
        let mut folders = self.0.lock();
        let known = folders.get((metadata.dev(), metadata.ino()))?;
        known.short_name(folder, name)
    }

    pub(crate) fn all_short_names(
        &self,
        layers: &Layers,
        folder: &Path,
    ) -> Arc<HashMap<String, String>> {
        const NONE: &str = "?";
        let _shared = Private::leave();
        let read = || {
            self.find(layers, folder, NONE).ok()?;
            let metadata = fs::metadata(layers.actual(folder)).ok()?;
            let mut folders = self.0.lock();
            let known = folders.get((metadata.dev(), metadata.ino()))?;
            Some(known.all_short_names(folder))
        };
        read().unwrap_or_default()
    }

    pub(crate) fn known(&self, layers: &Layers, path: &Path) -> Option<Identity> {
        let metadata = fs::metadata(layers.actual(path.parent()?)).ok()?;
        let identity = (metadata.dev(), metadata.ino());
        let changed = self.0.lock().known.get(&identity)?.changed;
        (changed == (metadata.mtime(), metadata.mtime_nsec())).then_some(identity)
    }

    pub(crate) fn follow(&self, folder: Identity, path: &Path, change: Change) {
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            return;
        };
        let _shared = Private::leave();
        let metadata = path.parent().and_then(|folder| fs::metadata(folder).ok());
        let mut folders = self.0.lock();
        let Some(metadata) = metadata else {
            folders.known.remove(&folder);
            return;
        };
        if let Some(known) = folders.get(folder) {
            known.changed = (metadata.mtime(), metadata.mtime_nsec());
            known.short = None;
            match change {
                Change::Added => {
                    known.names.insert(folded(name), name.to_owned());
                }
                Change::Removed => {
                    known.names.remove(&folded(name));
                    known.given.remove(name);
                }
            }
        }
    }
}
