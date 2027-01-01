use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use crate::error::{Error, Result};
use crate::event::{Change, ChangeKind, Event};
use crate::reach::Reach;
use crate::tree;

const READ_BUFFER: usize = 16 * 1024;

#[derive(Debug)]
pub struct Watches {
    inotify: OwnedFd,
    spots: HashMap<i32, Spot>,
    lost: BTreeMap<PathBuf, Reach>,
    anchors: HashSet<i32>,
}

#[derive(Debug)]
struct Spot {
    path: PathBuf,
    root: PathBuf,
    reach: Reach,
}

impl Watches {
    pub fn new() -> Result<Watches> {
        let inotify = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)
            .map_err(|error| Error::Open(error.into()))?;
        Ok(Watches {
            inotify,
            spots: HashMap::new(),
            lost: BTreeMap::new(),
            anchors: HashSet::new(),
        })
    }

    pub fn watch(&mut self, path: &Path, reach: Reach) -> Result<()> {
        self.add(path, path, reach)?;
        self.lost.remove(path);
        if reach == Reach::Tree {
            for folder in tree::walk(path).folders {
                if folder != path {
                    self.add_below(&folder, path);
                }
            }
        }
        Ok(())
    }

    /// Like [`Watches::watch`], but a missing `path` is watched once it is there.
    pub fn await_path(&mut self, path: &Path, reach: Reach) -> Result<()> {
        match self.watch(path, reach) {
            Err(Error::NotFound(_)) => {
                self.lost.insert(path.to_path_buf(), reach);
                self.settle(&mut Vec::new());
                Ok(())
            }
            settled => settled,
        }
    }

    pub fn unwatch(&mut self, path: &Path) {
        self.lost.remove(path);
        self.release(path);
    }

    fn release(&mut self, root: &Path) {
        let (inotify, anchors) = (&self.inotify, &self.anchors);
        self.spots.retain(|descriptor, spot| {
            if spot.root != root {
                return true;
            }
            match anchors.contains(descriptor) {
                true => keep_anchor(inotify, &spot.path),
                false => forget(inotify, *descriptor, &spot.path),
            }
            false
        });
    }

    pub fn read(&mut self) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        let mut grown: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut moved: Vec<PathBuf> = Vec::new();
        let mut gone: Vec<(PathBuf, Reach)> = Vec::new();
        let mut is_unsettled = false;
        let mut buffer = [MaybeUninit::<u8>::uninit(); READ_BUFFER];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(error) => return Err(Error::Read(error.into())),
            };
            let flags = event.events();
            if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                events.push(Event::Lost);
                is_unsettled = true;
                continue;
            }
            is_unsettled |= self.anchors.contains(&event.wd());
            if flags.contains(ReadFlags::IGNORED) {
                self.anchors.remove(&event.wd());
                if let Some(spot) = self.spots.remove(&event.wd())
                    && spot.path == spot.root
                {
                    gone.push((spot.root, spot.reach));
                }
                continue;
            }
            let Some(spot) = self.spots.get(&event.wd()) else {
                continue;
            };
            let named = event.file_name().filter(|name| !name.is_empty());
            let path = match named {
                Some(name) => spot.path.join(OsStr::from_bytes(name.to_bytes())),
                None => spot.path.clone(),
            };
            let own = flags.intersects(ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF);
            if own {
                if spot.path != spot.root {
                    continue;
                }
                gone.push((spot.root.clone(), spot.reach));
            }
            if spot.reach == Reach::Tree && flags.contains(ReadFlags::ISDIR) {
                if flags.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO) {
                    grown.push((path.clone(), spot.root.clone()));
                }
                if flags.contains(ReadFlags::MOVED_FROM) {
                    moved.push(path.clone());
                }
            }
            events.extend(kinds(flags, spot.reach).map(|kind| {
                Event::Changed(Change {
                    path: path.clone(),
                    kind,
                })
            }));
        }
        for folder in moved {
            self.forget_below(&folder);
        }
        for (folder, root) in grown {
            let found = tree::walk(&folder);
            for below in &found.folders {
                self.add_below(below, &root);
            }
            let appeared = found
                .folders
                .into_iter()
                .filter(|below| *below != folder)
                .chain(found.files);
            events.extend(appeared.map(|path| {
                Event::Changed(Change {
                    path,
                    kind: ChangeKind::Created,
                })
            }));
        }
        is_unsettled |= !gone.is_empty();
        for (root, reach) in gone {
            self.release(&root);
            if reach != Reach::Uses {
                self.lost.insert(root, reach);
            }
        }
        if is_unsettled {
            self.settle(&mut events);
        }
        Ok(events)
    }

    fn settle(&mut self, events: &mut Vec<Event>) {
        let mut needed = HashSet::new();
        for (root, reach) in std::mem::take(&mut self.lost) {
            loop {
                let above = tree::nearest_above(&root);
                let anchor = above.and_then(|above| self.anchor(above));
                if self.watch(&root, reach).is_ok() {
                    events.extend(tree::appeared(&root, reach));
                    break;
                }
                if tree::nearest_above(&root) == above {
                    needed.extend(anchor);
                    self.lost.insert(root, reach);
                    break;
                }
            }
        }
        for stale in self.anchors.difference(&needed) {
            if !self.spots.contains_key(stale) {
                forget(&self.inotify, *stale, Path::new(""));
            }
        }
        self.anchors = needed;
    }

    fn anchor(&mut self, folder: &Path) -> Option<i32> {
        let added = flags(Reach::Entries) | WatchFlags::MASK_ADD;
        let descriptor = inotify::add_watch(&self.inotify, folder, added)
            .inspect_err(|error| {
                tracing::debug!(%error, path = %folder.display(), "failed to await a lost folder");
            })
            .ok()?;
        self.anchors.insert(descriptor);
        Some(descriptor)
    }

    fn add(&mut self, path: &Path, root: &Path, reach: Reach) -> Result<()> {
        let descriptor = match inotify::add_watch(&self.inotify, path, flags(reach)) {
            Ok(descriptor) => descriptor,
            Err(Errno::NOENT) => return Err(Error::NotFound(path.to_path_buf())),
            Err(Errno::NOSPC) => return Err(Error::Limit(path.to_path_buf())),
            Err(error) => {
                return Err(Error::Watch {
                    path: path.to_path_buf(),
                    source: error.into(),
                });
            }
        };
        let wider = self
            .spots
            .get(&descriptor)
            .map(|spot| spot.reach)
            .filter(|known| *known > reach);
        if let Some(known) = wider {
            let _ = inotify::add_watch(&self.inotify, path, flags(known));
            return Ok(());
        }
        self.spots.insert(
            descriptor,
            Spot {
                path: path.to_path_buf(),
                root: root.to_path_buf(),
                reach,
            },
        );
        Ok(())
    }

    fn add_below(&mut self, folder: &Path, root: &Path) {
        if let Err(error) = self.add(folder, root, Reach::Tree) {
            tracing::debug!(%error, "failed to watch folder");
        }
    }

    fn forget_below(&mut self, folder: &Path) {
        let inotify = &self.inotify;
        self.spots.retain(|descriptor, spot| {
            if !spot.path.starts_with(folder) {
                return true;
            }
            forget(inotify, *descriptor, &spot.path);
            false
        });
    }
}

impl AsFd for Watches {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }
}

fn keep_anchor(inotify: &OwnedFd, path: &Path) {
    if let Err(error) = inotify::add_watch(inotify, path, flags(Reach::Entries)) {
        tracing::debug!(%error, path = %path.display(), "failed to await a lost folder");
    }
}

fn forget(inotify: &OwnedFd, descriptor: i32, path: &Path) {
    if let Err(error) = inotify::remove_watch(inotify, descriptor)
        && error != Errno::INVAL
    {
        tracing::debug!(%error, path = %path.display(), "failed to stop watching");
    }
}

fn flags(reach: Reach) -> WatchFlags {
    let entries = WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF;
    match reach {
        Reach::Uses => WatchFlags::OPEN | WatchFlags::CLOSE_WRITE | WatchFlags::CLOSE_NOWRITE,
        Reach::Entries => entries,
        Reach::Contents | Reach::Tree => {
            entries | WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE | WatchFlags::ATTRIB
        }
    }
}

fn kinds(flags: ReadFlags, reach: Reach) -> impl Iterator<Item = ChangeKind> {
    let closed = match reach {
        Reach::Uses => ChangeKind::Closed,
        Reach::Entries | Reach::Contents | Reach::Tree => ChangeKind::Written,
    };
    [
        (ReadFlags::CREATE | ReadFlags::MOVED_TO, ChangeKind::Created),
        (
            ReadFlags::DELETE
                | ReadFlags::MOVED_FROM
                | ReadFlags::DELETE_SELF
                | ReadFlags::MOVE_SELF,
            ChangeKind::Removed,
        ),
        (ReadFlags::MODIFY, ChangeKind::Modified),
        (ReadFlags::CLOSE_WRITE, closed),
        (ReadFlags::ATTRIB, ChangeKind::Metadata),
        (ReadFlags::OPEN, ChangeKind::Opened),
        (ReadFlags::CLOSE_NOWRITE, ChangeKind::Closed),
    ]
    .into_iter()
    .filter(move |(mask, _)| flags.intersects(*mask))
    .map(|(_, kind)| kind)
    .filter(move |kind| {
        reach != Reach::Uses || matches!(kind, ChangeKind::Opened | ChangeKind::Closed)
    })
}
