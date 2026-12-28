use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rikka_format::{numbered_name_within, shortened_name};

use crate::error::{Error, Result};
use crate::info::{INFO_SUFFIX, Info};
use crate::store::Store;

const OWNER_ACCESS: u32 = 0o700;

const LONGEST_NAME: usize = 255 - INFO_SUFFIX.len();

#[derive(Clone, Debug)]
pub struct TrashEntry {
    pub path: PathBuf,
    /// Where the item was, unknown when its record is missing or damaged.
    pub original: Option<PathBuf>,
    pub deleted: Option<SystemTime>,
}

#[must_use]
pub fn can_trash(path: &Path) -> bool {
    Store::for_path(path).is_ok()
}

pub fn trash(path: &Path) -> Result<PathBuf> {
    if std::fs::symlink_metadata(path).is_err() {
        return Err(Error::NotFound(path.to_owned()));
    }
    let store = Store::for_path(path)?;
    store.ensure()?;

    let original = path.file_name().unwrap_or(OsStr::new("file"));
    let (name, info_path) = reserve_name(&store, original)?;

    let record = Info::new(store.record_path(path));
    if let Err(error) = std::fs::write(&info_path, record.to_file()) {
        discard_reserved_info(&info_path);
        return Err(Error::Io {
            path: info_path,
            source: error,
        });
    }

    let destination = store.files().join(&name);
    match rikka_fs::rename_new(path, &destination) {
        Ok(()) => Ok(destination),
        Err(error) => {
            discard_reserved_info(&info_path);
            Err(Error::Io {
                path: path.to_owned(),
                source: error,
            })
        }
    }
}

fn reserve_name(store: &Store, original: &OsStr) -> Result<(OsString, PathBuf)> {
    let readable = original.to_string_lossy();
    let first = match original.len() <= LONGEST_NAME {
        true => original.to_owned(),
        false => OsString::from(shortened_name(&readable, LONGEST_NAME)),
    };
    let numbered = |index| OsString::from(numbered_name_within(&readable, index, LONGEST_NAME));
    let candidates = std::iter::once(first).chain((2..).map(numbered));
    for candidate in candidates {
        if std::fs::symlink_metadata(store.files().join(&candidate)).is_ok() {
            continue;
        }
        let info_path = store.info_of(&candidate);
        match std::fs::File::create_new(&info_path) {
            Ok(_) => return Ok((candidate, info_path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(Error::Io {
                    path: info_path,
                    source: error,
                });
            }
        }
    }
    unreachable!("candidate names are unbounded")
}

#[must_use]
pub fn entries() -> Vec<TrashEntry> {
    let mut found = Vec::new();
    for store in Store::all() {
        let Ok(reading) = std::fs::read_dir(store.files()) else {
            continue;
        };
        for entry in reading.flatten() {
            let record = read_record(&store.info_of(&entry.file_name()));
            found.push(TrashEntry {
                path: entry.path(),
                original: record
                    .as_ref()
                    .map(|record| store.resolve_path(record.path())),
                deleted: record.as_ref().and_then(Info::deleted_at),
            });
        }
    }
    found
}

fn read_record(info_path: &Path) -> Option<Info> {
    Info::parse(&std::fs::read_to_string(info_path).ok()?)
}

/// Makes the home trash when it is missing, so that it can be watched.
pub fn ensure_home() -> Result<()> {
    Store::home().map_or(Ok(()), |home| home.ensure())
}

/// Every folder whose direct children are trashed items.
#[must_use]
pub fn folders() -> Vec<PathBuf> {
    Store::all()
        .iter()
        .map(Store::files)
        .filter(|files| files.is_dir())
        .collect()
}

#[must_use]
pub fn holds(path: &Path) -> bool {
    Store::containing(path).is_some_and(|store| path != store.files())
}

#[must_use]
pub fn is_top_level(path: &Path) -> bool {
    Store::containing(path).is_some_and(|store| path.parent() == Some(store.files().as_path()))
}

pub fn restore(path: &Path) -> Result<PathBuf> {
    let store = Store::containing(path).ok_or_else(|| Error::Unsupported(path.to_owned()))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::NotFound(path.to_owned()))?;
    let info_path = store.info_of(name);
    let record = read_record(&info_path).ok_or_else(|| Error::Unsupported(path.to_owned()))?;

    let original = store.resolve_path(record.path());
    if let Some(parent) = original.parent() {
        std::fs::create_dir_all(parent).map_err(Error::io(parent))?;
    }
    rikka_fs::rename_new(path, &original).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => Error::Exists(original.clone()),
        _ => Error::Io {
            path: path.to_owned(),
            source: error,
        },
    })?;
    remove_info(&info_path)?;
    Ok(original)
}

pub fn erase(path: &Path) -> Result<()> {
    let store = Store::containing(path)
        .filter(|store| path != store.files())
        .ok_or_else(|| Error::Unsupported(path.to_owned()))?;
    match remove(path) {
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                && unlock_folder(&store, path) =>
        {
            remove(path)
        }
        removed => removed,
    }
    .map_err(Error::io(path))?;
    if path.parent() == Some(store.files().as_path())
        && let Some(name) = path.file_name()
    {
        remove_info(&store.info_of(name))?;
    }
    Ok(())
}

fn remove(path: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return std::fs::remove_file(path);
    }
    match std::fs::remove_dir(path) {
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
            std::fs::remove_dir_all(path)
        }
        removed => removed,
    }
}

fn unlock_folder(store: &Store, path: &Path) -> bool {
    let Some(folder) = path.parent().filter(|folder| *folder != store.files()) else {
        return false;
    };
    std::fs::symlink_metadata(folder).is_ok_and(|metadata| {
        metadata.mode() & OWNER_ACCESS != OWNER_ACCESS
            && rikka_fs::set_mode(folder, metadata.mode() | OWNER_ACCESS).is_ok()
    })
}

fn remove_info(info_path: &Path) -> Result<()> {
    match std::fs::remove_file(info_path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Error::Io {
            path: info_path.to_owned(),
            source: error,
        }),
        _ => Ok(()),
    }
}

fn discard_reserved_info(info_path: &Path) {
    drop(std::fs::remove_file(info_path));
}
