use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rikka_mounts::{Mount, containing_among};

use crate::item::Item;

#[derive(Debug)]
pub(crate) struct Entry {
    path: PathBuf,
    drive: Option<PathBuf>,
    identity: Option<Identity>,
    presence: Presence,
}

#[derive(Debug)]
enum Presence {
    Here(Item),
    Away,
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    device: u64,
    inode: u64,
    born: SystemTime,
}

impl Identity {
    pub(crate) fn read(path: &Path) -> Option<Identity> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        Some(Identity {
            device: metadata.dev(),
            inode: metadata.ino(),
            born: metadata.created().ok()?,
        })
    }
}

pub(crate) struct Drives(Vec<Mount>);

impl Drives {
    pub(crate) fn read() -> Drives {
        Drives(rikka_mounts::mounts())
    }

    fn holding(&self, path: &Path) -> Option<&Path> {
        containing_among(&self.0, path).map(|mount| mount.at.as_path())
    }
}

impl Entry {
    pub(crate) fn unread(path: PathBuf, drive: Option<PathBuf>) -> Entry {
        Entry {
            path,
            drive,
            identity: None,
            presence: Presence::Gone,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn folder(&self) -> Option<&Path> {
        self.path.parent()
    }

    pub(crate) fn drive(&self) -> Option<&Path> {
        self.drive.as_deref()
    }

    pub(crate) fn item(&self) -> Option<&Item> {
        match &self.presence {
            Presence::Here(item) => Some(item),
            Presence::Away | Presence::Gone => None,
        }
    }

    pub(crate) fn is_gone(&self) -> bool {
        matches!(self.presence, Presence::Gone)
    }

    pub(crate) fn refresh(&mut self, drives: &Drives) {
        let drive = drives.holding(&self.path);
        self.presence = match Item::read(&self.path) {
            Some(item) => {
                self.identity = Identity::read(&self.path);
                self.drive = drive.map(Path::to_owned);
                Presence::Here(item)
            }
            None if self.drive.is_some() && self.drive.as_deref() != drive => Presence::Away,
            None => Presence::Gone,
        };
    }

    pub(crate) fn changed_drive(&self, drives: &Drives) -> bool {
        let holds = self.drive.as_deref() == drives.holding(&self.path);
        match self.presence {
            Presence::Here(_) => !holds,
            Presence::Away => holds,
            Presence::Gone => false,
        }
    }

    pub(crate) fn was(&self, identity: Identity) -> bool {
        self.is_gone() && self.identity == Some(identity)
    }

    pub(crate) fn move_to(&mut self, path: &Path, drives: &Drives) {
        self.path = path.to_owned();
        self.refresh(drives);
    }
}
