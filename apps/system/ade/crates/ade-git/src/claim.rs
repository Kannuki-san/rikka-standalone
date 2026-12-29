use std::fs::{File, TryLockError};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

const ROOT: &str = "root";
const ORIGIN: &str = "origin";
const LOCK: &str = "lock";
const SLOTS: usize = 16;
const NAME: usize = 24;
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

static SWEPT: Once = Once::new();

#[derive(Debug)]
pub(crate) struct Claim {
    folder: PathBuf,
    _lock: File,
}

impl Claim {
    pub(crate) fn take(store: &Path, root: &Path) -> Result<Claim> {
        SWEPT.call_once(|| sweep(store));
        let named = rikka_types::hex::encode(Sha256::digest(root.as_os_str().as_bytes()));
        for slot in 0..SLOTS {
            let folder = store.join(format!("{}-{slot}", &named[..NAME]));
            let claimed = claim(&folder).map_err(|error| Error::Create {
                path: folder.clone(),
                reason: error.to_string(),
            })?;
            let Some(lock) = claimed else {
                continue;
            };
            std::fs::write(folder.join(ROOT), root.as_os_str().as_bytes()).map_err(|error| {
                Error::Create {
                    path: folder.clone(),
                    reason: error.to_string(),
                }
            })?;
            return Ok(Claim {
                folder,
                _lock: lock,
            });
        }
        Err(Error::Create {
            path: store.to_owned(),
            reason: "every snapshot of this folder is in use".to_owned(),
        })
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn is_of(&self, origin: Option<&Path>) -> bool {
        std::fs::read(self.folder.join(ORIGIN)).is_ok_and(|kept| kept == written(origin))
    }

    pub(crate) fn belongs_to(&self, origin: Option<&Path>) -> std::io::Result<()> {
        std::fs::write(self.folder.join(ORIGIN), written(origin))
    }
}

fn written(origin: Option<&Path>) -> &[u8] {
    origin.map_or(b"", |origin| origin.as_os_str().as_bytes())
}

fn claim(folder: &Path) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(folder)?;
    let lock = File::create(folder.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn sweep(store: &Path) {
    let Ok(listing) = std::fs::read_dir(store) else {
        return;
    };
    for folder in listing.flatten().map(|entry| entry.path()) {
        if !is_stale(&folder) {
            continue;
        }
        let removed = claim(&folder).and_then(|claimed| match claimed {
            Some(_lock) => std::fs::remove_dir_all(&folder),
            None => Ok(()),
        });
        if let Err(error) = removed {
            tracing::debug!(%error, path = %folder.display(), "failed to remove old snapshots");
        }
    }
}

fn is_stale(folder: &Path) -> bool {
    let root = std::fs::read(folder.join(ROOT))
        .map(|root| PathBuf::from(std::ffi::OsStr::from_bytes(&root)));
    let used = folder
        .join(LOCK)
        .metadata()
        .and_then(|lock| lock.modified());
    let is_unused = used.is_ok_and(|used| {
        SystemTime::now()
            .duration_since(used)
            .is_ok_and(|since| since > UNUSED)
    });
    is_unused || root.is_ok_and(|root| !root.is_dir())
}
