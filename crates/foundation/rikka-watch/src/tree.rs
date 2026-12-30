use std::collections::HashSet;
use std::fs::{FileType, Metadata};
use std::path::{Path, PathBuf};

use crate::event::{Change, ChangeKind, Event};
use crate::reach::Reach;

#[derive(Debug, Default)]
pub(crate) struct Walk {
    pub(crate) folders: Vec<PathBuf>,
    pub(crate) files: Vec<PathBuf>,
}

pub(crate) fn walk(root: &Path) -> Walk {
    let mut seen = HashSet::new();
    let mut walk = Walk::default();
    let mut waiting = vec![root.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        let Ok(metadata) = std::fs::metadata(&folder) else {
            continue;
        };
        if !metadata.is_dir() {
            walk.files.push(folder);
            continue;
        }
        if !seen.insert(identity(&metadata, &folder)) {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&folder) {
            for entry in entries.flatten() {
                match entry.file_type() {
                    Ok(kind) if descends(kind) => waiting.push(entry.path()),
                    Ok(_) => walk.files.push(entry.path()),
                    Err(_) => {}
                }
            }
        }
        walk.folders.push(folder);
    }
    walk
}

pub(crate) fn nearest_above(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|above| above.is_dir())
}

pub(crate) fn appeared(root: &Path, reach: Reach) -> impl Iterator<Item = Event> {
    let within = match reach {
        Reach::Tree => {
            let Walk { folders, files } = walk(root);
            folders.into_iter().chain(files).collect()
        }
        Reach::Uses | Reach::Entries | Reach::Contents => {
            let entries = std::fs::read_dir(root).into_iter().flatten().flatten();
            entries.map(|entry| entry.path()).collect::<Vec<_>>()
        }
    };
    let root = root.to_path_buf();
    let below: Vec<PathBuf> = within.into_iter().filter(|path| *path != root).collect();
    std::iter::once(root).chain(below).map(|path| {
        Event::Changed(Change {
            path,
            kind: ChangeKind::Created,
        })
    })
}

#[cfg(unix)]
fn identity(metadata: &Metadata, _folder: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt as _;
    (metadata.dev(), metadata.ino())
}

#[cfg(unix)]
fn descends(kind: FileType) -> bool {
    kind.is_dir() || kind.is_symlink()
}

#[cfg(windows)]
fn identity(_metadata: &Metadata, folder: &Path) -> PathBuf {
    folder.to_path_buf()
}

#[cfg(windows)]
fn descends(kind: FileType) -> bool {
    kind.is_dir()
}
