use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_open::{path_to_uri, uri_to_path};
use rikka_sync::Mutex;
use rikka_watch::{ChangeKind, Event, Reach, Watcher};
use rikka_worker::Observable;
use serde::{Deserialize, Serialize};
use shell_kit::StateFile;

use crate::entry::{Drives, Entry, Identity};
use crate::item::Item;

#[derive(Clone)]
pub(crate) struct Keeper {
    shelf: Arc<Shelf>,
    watcher: Arc<Option<Watcher>>,
}

struct Shelf {
    held: Mutex<Held>,
    shown: Observable<Arc<[Item]>>,
    file: Option<StateFile>,
}

#[derive(Default)]
struct Held {
    loaded: bool,
    entries: Vec<Entry>,
    saved: Vec<Saved>,
    watched: HashSet<PathBuf>,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct Saved {
    file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drive: Option<String>,
}

impl Saved {
    fn from_entry(entry: &Entry) -> Saved {
        Saved {
            file: path_to_uri(entry.path()),
            drive: entry.drive().map(path_to_uri),
        }
    }

    fn entry(&self) -> Option<Entry> {
        let drive = self.drive.as_deref().and_then(uri_to_path);
        Some(Entry::unread(uri_to_path(&self.file)?, drive))
    }
}

impl Keeper {
    pub(crate) fn new(file: Option<StateFile>) -> Keeper {
        let shelf = Arc::new(Shelf {
            held: Mutex::default(),
            shown: Observable::default(),
            file,
        });
        let following = Arc::clone(&shelf);
        let watcher = Watcher::spawn(move |event| following.heard(&event))
            .inspect_err(|error| tracing::warn!("cannot follow stashed files: {error}"))
            .ok();
        Keeper {
            shelf,
            watcher: Arc::new(watcher),
        }
    }

    pub(crate) fn shown(&self) -> &Observable<Arc<[Item]>> {
        &self.shelf.shown
    }

    pub(crate) fn load(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        self.change(|held| {
            paths.extend(held.entries.iter().map(|entry| entry.path().to_owned()));
            true
        });
        paths
    }

    pub(crate) fn add(&self, files: Vec<PathBuf>) -> bool {
        let mut seen = HashSet::new();
        let mut arrived: Vec<Entry> = files
            .into_iter()
            .filter(|path| seen.insert(path.clone()))
            .map(|path| Entry::unread(path, None))
            .collect();
        let mut added = false;
        self.change(|held| {
            self.watch(&mut held.watched, &arrived);
            let drives = Drives::read();
            for entry in &mut arrived {
                entry.refresh(&drives);
            }
            arrived.retain(|entry| entry.item().is_some());
            added = !arrived.is_empty();
            held.entries
                .retain(|entry| arrived.iter().all(|new| new.path() != entry.path()));
            held.entries.splice(0..0, arrived);
            added
        });
        added
    }

    pub(crate) fn remove(&self, paths: &[Arc<Path>]) {
        self.change(|held| {
            let before = held.entries.len();
            held.entries
                .retain(|entry| paths.iter().all(|path| **path != *entry.path()));
            held.entries.len() != before
        });
    }

    pub(crate) fn clear(&self) -> Vec<PathBuf> {
        let mut cleared = Vec::new();
        self.change(|held| {
            cleared.extend(held.entries.drain(..).map(|entry| entry.path().to_owned()));
            !cleared.is_empty()
        });
        cleared
    }

    pub(crate) fn drives_changed(&self) {
        self.change(|held| {
            let drives = Drives::read();
            let mut moved: Vec<&mut Entry> = held
                .entries
                .iter_mut()
                .filter(|entry| entry.changed_drive(&drives))
                .collect();
            for entry in &moved {
                if let (Some(watcher), Some(folder)) = (&*self.watcher, entry.folder())
                    && held.watched.remove(folder)
                {
                    watcher.unwatch(folder);
                }
            }
            self.watch(&mut held.watched, moved.iter().map(|entry| &**entry));
            for entry in &mut moved {
                entry.refresh(&drives);
            }
            !moved.is_empty()
        });
    }

    fn change(&self, change: impl FnOnce(&mut Held) -> bool) {
        self.shelf.change(|held| {
            let unread = !std::mem::replace(&mut held.loaded, true);
            if unread {
                self.read(held);
            }
            let changed = change(held);
            self.unwatch_unneeded(held);
            unread || changed
        });
    }

    fn read(&self, held: &mut Held) {
        held.saved = self
            .shelf
            .file
            .as_ref()
            .map(StateFile::load_json)
            .unwrap_or_default();
        held.entries = held.saved.iter().filter_map(Saved::entry).collect();
        self.watch(&mut held.watched, &held.entries);
        let drives = Drives::read();
        for entry in &mut held.entries {
            entry.refresh(&drives);
        }
    }

    fn watch<'e>(
        &self,
        watched: &mut HashSet<PathBuf>,
        entries: impl IntoIterator<Item = &'e Entry>,
    ) {
        let Some(watcher) = &*self.watcher else {
            return;
        };
        for folder in entries.into_iter().filter_map(Entry::folder) {
            if watched.contains(folder) {
                continue;
            }
            match watcher.await_path(folder, Reach::Entries) {
                Ok(()) => drop(watched.insert(folder.to_owned())),
                Err(error) => {
                    tracing::debug!("cannot follow `{}`: {error}", folder.display());
                }
            }
        }
    }

    fn unwatch_unneeded(&self, held: &mut Held) {
        let Some(watcher) = &*self.watcher else {
            return;
        };
        let needed: HashSet<&Path> = held.entries.iter().filter_map(Entry::folder).collect();
        held.watched.retain(|folder| {
            let needed = needed.contains(folder.as_path());
            if !needed {
                watcher.unwatch(folder);
            }
            needed
        });
    }
}

impl Shelf {
    fn change(&self, change: impl FnOnce(&mut Held) -> bool) {
        let mut held = self.held.lock();
        if !change(&mut held) {
            return;
        }
        let items = held.entries.iter().filter_map(Entry::item).cloned();
        self.shown.update(items.collect());
        let saved: Vec<Saved> = held
            .entries
            .iter()
            .filter(|entry| !entry.is_gone())
            .map(Saved::from_entry)
            .collect();
        if held.saved == saved {
            return;
        }
        if let Some(file) = &self.file {
            match serde_json::to_string(&saved) {
                Ok(document) => file.save(document),
                Err(error) => tracing::error!("failed to encode the stash: {error}"),
            }
        }
        held.saved = saved;
    }

    fn heard(&self, event: &Event) {
        self.change(|held| match event {
            Event::Lost => held.refresh(|_| true),
            Event::Changed(change) if change.kind.alters_listing() => {
                held.refresh(|path| path.starts_with(&change.path))
                    || (change.kind == ChangeKind::Created && held.follow(&change.path))
            }
            Event::Changed(_) => false,
        });
    }
}

impl Held {
    fn refresh(&mut self, touched: impl Fn(&Path) -> bool) -> bool {
        let mut touched = self
            .entries
            .iter_mut()
            .filter(|entry| touched(entry.path()))
            .peekable();
        if touched.peek().is_none() {
            return false;
        }
        let drives = Drives::read();
        touched.for_each(|entry| entry.refresh(&drives));
        true
    }

    fn follow(&mut self, path: &Path) -> bool {
        if !self.entries.iter().any(Entry::is_gone) {
            return false;
        }
        let Some(identity) = Identity::read(path) else {
            return false;
        };
        let renamed = self.entries.iter_mut().find(|entry| entry.was(identity));
        match renamed {
            Some(entry) => {
                entry.move_to(path, &Drives::read());
                true
            }
            None => false,
        }
    }
}
