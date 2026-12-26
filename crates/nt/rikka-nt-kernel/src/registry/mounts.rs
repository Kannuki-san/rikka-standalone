use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use rikka_nt_abi::NtStatus;
use rikka_nt_hive::{Change, Hive, Tree, TreeValue, folded};
use rikka_nt_shared::{Mutex, Private};

use super::{Contents, Key, Registry};
use crate::files::{missing, replace_contents};
use crate::session::Session;

const DAMAGED: NtStatus = NtStatus(0xc000_014c);

fn is_within(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

#[derive(Debug)]
pub(crate) struct Mount {
    path: String,
    key: Arc<Key>,
    file: PathBuf,
    is_changed: AtomicBool,
    volatile: Mutex<BTreeSet<String>>,
}

impl Mount {
    pub(crate) fn key(&self) -> &Arc<Key> {
        &self.key
    }

    fn note(&self, change: &Change) {
        self.is_changed.store(true, Ordering::Release);
        if let Change::CreateKey {
            path,
            is_volatile: true,
            ..
        } = change
        {
            self.volatile.lock().insert(folded(path));
        }
    }

    fn tree_of(&self, key: &Key) -> Result<Tree, NtStatus> {
        let mut subkeys = Vec::new();
        for name in key.subkey_names()?.iter() {
            if let Some(below) = key.subkey(name)?
                && !self.volatile.lock().contains(&folded(&below.path))
            {
                subkeys.push(self.tree_of(&below)?);
            }
        }
        Ok(tree(key, subkeys))
    }

    pub(crate) fn store(&self) -> Result<(), NtStatus> {
        if !self.is_changed.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        replace_contents(&self.file, &self.tree_of(&self.key)?.to_bytes())
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        if let Err(status) = self.store() {
            tracing::error!(%status, file = %self.file.display(), "failed to write hive");
        }
        Session::current().registry.detach(&self.key);
    }
}

fn tree(key: &Key, subkeys: Vec<Tree>) -> Tree {
    let class = key.class();
    Tree {
        name: key.name.clone(),
        class: (!class.is_empty()).then(|| class.to_owned()),
        written: key.written(),
        values: key
            .values()
            .into_iter()
            .map(|value| TreeValue {
                name: value.name,
                kind: value.kind,
                data: value.data,
            })
            .collect(),
        subkeys,
    }
}

pub(crate) fn hive_of(key: &Key) -> Result<Vec<u8>, NtStatus> {
    fn whole(key: &Key) -> Result<Tree, NtStatus> {
        let mut subkeys = Vec::new();
        for name in key.subkey_names()?.iter() {
            if let Some(below) = key.subkey(name)?
                && below.link.is_none()
            {
                subkeys.push(whole(&below)?);
            }
        }
        Ok(tree(key, subkeys))
    }
    Ok(whole(key)?.to_bytes())
}

#[derive(Debug)]
struct Held {
    path: String,
    file: PathBuf,
    mount: Weak<Mount>,
    _until_unloaded: Option<Arc<Mount>>,
}

#[derive(Debug, Default)]
pub(super) struct Mounts(Mutex<Vec<Held>>);

impl Mounts {
    pub(super) fn of(&self, path: &str) -> Option<Arc<Mount>> {
        let held = self.0.lock();
        if held.is_empty() {
            return None;
        }
        let path = folded(path);
        held.iter()
            .find(|held| is_within(&path, &held.path))?
            .mount
            .upgrade()
    }

    fn of_file(&self, file: &Path) -> Option<Arc<Mount>> {
        let held = self.0.lock();
        held.iter().find(|held| held.file == file)?.mount.upgrade()
    }

    fn hold(&self, mount: &Arc<Mount>, until_unloaded: bool) {
        self.0.lock().push(Held {
            path: mount.path.clone(),
            file: mount.file.clone(),
            mount: Arc::downgrade(mount),
            _until_unloaded: until_unloaded.then(|| mount.clone()),
        });
    }

    fn release(&self, path: &str) -> Option<Held> {
        let mut held = self.0.lock();
        let at = held.iter().position(|held| held.path == path)?;
        Some(held.swap_remove(at))
    }

    fn all(&self) -> Vec<Arc<Mount>> {
        let held = self.0.lock();
        held.iter()
            .filter_map(|held| held.mount.upgrade())
            .collect()
    }
}

impl Registry {
    pub(super) fn change_mounted(&self, change: &Change) -> bool {
        let Some(mount) = self.mounts.of(change.path()) else {
            return false;
        };
        mount.note(change);
        self.apply(change.clone());
        true
    }

    pub(crate) fn mount_of(&self, key: &Key) -> Option<Arc<Mount>> {
        self.mounts.of(&key.path)
    }

    pub(crate) fn load_file(
        &self,
        path: &str,
        file: &Path,
        is_of_program: bool,
    ) -> Result<Arc<Mount>, NtStatus> {
        let _shared = Private::leave();
        if let Some(known) = self.mounts.of_file(file) {
            return if is_of_program {
                Ok(known)
            } else {
                Err(NtStatus::SHARING_VIOLATION)
            };
        }
        if self.open(None, path).is_ok() {
            return Err(NtStatus::SHARING_VIOLATION);
        }
        let (parent, name) = path.rsplit_once('\\').ok_or(NtStatus::ACCESS_DENIED)?;
        let parent = self.open(None, parent)?;
        let bytes = match std::fs::read(Session::current().volume.layers().actual(file)) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(NtStatus::ACCESS_DENIED);
            }
            _ => {
                let empty = Tree {
                    name: "ROOT".to_owned(),
                    ..Tree::default()
                };
                let bytes = empty.to_bytes();
                replace_contents(file, &bytes).map_err(|_| missing(file))?;
                bytes
            }
        };
        let hive = Hive::new(Contents::Read(bytes)).map_err(|_| DAMAGED)?;
        let key = parent.attach(name, Some(Arc::new(hive)));
        let key = key.map_err(|_| DAMAGED)?;
        let mount = Arc::new(Mount {
            path: folded(path),
            key,
            file: file.to_owned(),
            is_changed: AtomicBool::new(false),
            volatile: Mutex::default(),
        });
        self.mounts.hold(&mount, !is_of_program);
        Ok(mount)
    }

    fn detach(&self, key: &Key) {
        self.mounts.release(&folded(&key.path));
        let parent = key.path.rsplit_once('\\');
        let parent = parent.and_then(|(parent, _)| self.open(None, parent).ok());
        if let Some(parent) = parent {
            let mut changes = parent.changes.lock();
            changes.names = None;
            changes.subkeys.remove(&folded(&key.name));
        }
    }

    pub(crate) fn unload(&self, key: &Key) -> Result<(), NtStatus> {
        let held = self.mounts.release(&folded(&key.path));
        let mount = held.and_then(|held| held.mount.upgrade());
        let mount = mount.ok_or(NtStatus::INVALID_PARAMETER)?;
        mount.store()?;
        self.detach(key);
        Ok(())
    }

    pub(crate) fn store_mounted(&self) {
        for mount in self.mounts.all() {
            if let Err(status) = mount.store() {
                tracing::error!(%status, file = %mount.file.display(), "failed to write hive");
            }
        }
    }
}
