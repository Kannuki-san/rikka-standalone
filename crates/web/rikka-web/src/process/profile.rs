use std::path::{Path, PathBuf};
use std::time::Duration;

use rikka_sync::{Condvar, Mutex};
use tempfile::TempDir;

use crate::error::{Error, Result};

static CLAIMED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static RELEASED: Condvar = Condvar::new();

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    Persistent(PathBuf),
    #[default]
    Ephemeral,
}

impl Profile {
    #[must_use]
    pub fn is_ephemeral(&self) -> bool {
        matches!(self, Profile::Ephemeral)
    }

    pub(crate) fn prepare(&self) -> Result<PreparedProfile> {
        match self {
            Profile::Persistent(path) => {
                if !path.is_absolute() {
                    return Err(Error::RelativePath(path.clone()));
                }
                std::fs::create_dir_all(path).map_err(|source| Error::Profile {
                    path: path.clone(),
                    source,
                })?;
                Ok(PreparedProfile::Kept(path.clone()))
            }
            Profile::Ephemeral => tempfile::Builder::new()
                .prefix("rikka-web-")
                .tempdir()
                .map(PreparedProfile::Scratch)
                .map_err(|source| Error::Profile {
                    path: std::env::temp_dir(),
                    source,
                }),
        }
    }
}

#[derive(Debug)]
pub(crate) enum PreparedProfile {
    Kept(PathBuf),
    Scratch(TempDir),
}

impl PreparedProfile {
    pub(crate) fn claim(self, patience: Duration) -> Result<ProfileFolder> {
        match self {
            PreparedProfile::Kept(path) => Claim::take(path, patience).map(ProfileFolder::Kept),
            PreparedProfile::Scratch(folder) => Ok(ProfileFolder::Scratch(folder)),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Claim(PathBuf);

impl Claim {
    fn take(path: PathBuf, patience: Duration) -> Result<Claim> {
        let (mut claimed, _) = RELEASED
            .wait_timeout_while(CLAIMED.lock(), patience, |claimed| claimed.contains(&path));
        if claimed.contains(&path) {
            return Err(Error::ProfileInUse(path));
        }
        claimed.push(path.clone());
        Ok(Claim(path))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        CLAIMED.lock().retain(|claimed| *claimed != self.0);
        RELEASED.notify_all();
    }
}

#[derive(Debug)]
pub(crate) enum ProfileFolder {
    Kept(Claim),
    Scratch(TempDir),
}

impl ProfileFolder {
    pub(crate) fn path(&self) -> &Path {
        match self {
            ProfileFolder::Kept(claim) => &claim.0,
            ProfileFolder::Scratch(folder) => folder.path(),
        }
    }
}
