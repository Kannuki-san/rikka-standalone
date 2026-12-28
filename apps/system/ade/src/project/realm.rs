use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rikka_app::prelude::*;

use crate::labels;

const PROJECTS: &str = "rikka-ade/projects";
const CHATS: &str = "rikka-ade/chats";
const DESK: &str = "desk";
const THREADS: &str = "threads";
const FILES: &str = "files";
const TEMPORARY: &str = "temporary";

static CHAT_ROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| Some(chats()?.join(DESK)));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Realm {
    Chat,
    Project,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifetime {
    Kept,
    Temporary,
}

impl Realm {
    pub(crate) fn of(root: &Path) -> Realm {
        match chat_root() == Some(root) {
            true => Realm::Chat,
            false => Realm::Project,
        }
    }

    pub(crate) fn store(self, root: &Path) -> Option<PathBuf> {
        match self {
            Realm::Chat => Some(chats()?.join(THREADS)),
            Realm::Project => Some(
                rikka_dirs::data_home()?
                    .join(PROJECTS)
                    .join(ade_thread::named(root)),
            ),
        }
    }
}

pub(crate) fn chat_root() -> Option<&'static Path> {
    CHAT_ROOT.as_deref()
}

pub(crate) fn chat_folder(thread: &str, lifetime: Lifetime) -> Option<PathBuf> {
    let shelf = match lifetime {
        Lifetime::Kept => FILES,
        Lifetime::Temporary => TEMPORARY,
    };
    Some(chats()?.join(shelf).join(thread))
}

pub(crate) fn remove_folder(folder: &Path) {
    let removed = match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            make_removable(folder).and_then(|()| std::fs::remove_dir_all(folder))
        }
        removed => removed,
    };
    if let Err(error) = removed
        && error.kind() != ErrorKind::NotFound
    {
        tracing::warn!(%error, "failed to remove {}", folder.display());
    }
}

pub(crate) fn clear_temporary() {
    if let Some(chats) = chats() {
        remove_folder(&chats.join(TEMPORARY));
    }
}

pub(crate) fn leftovers() -> Vec<PathBuf> {
    let Some(chats) = chats() else {
        return Vec::new();
    };
    let kept: BTreeSet<OsString> = names_in(&chats.join(THREADS)).collect();
    let files = chats.join(FILES);
    let temporary = chats.join(TEMPORARY);
    names_in(&files)
        .filter(|name| !kept.contains(name))
        .map(|name| files.join(name))
        .chain(names_in(&temporary).map(|name| temporary.join(name)))
        .collect()
}

fn names_in(folder: &Path) -> impl Iterator<Item = OsString> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name())
}

fn make_removable(folder: &Path) -> io::Result<()> {
    rikka_fs::set_mode(folder, 0o700)?;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            make_removable(&entry.path())?;
        }
    }
    Ok(())
}

pub(crate) fn name_of(root: &Path) -> String {
    match Realm::of(root) {
        Realm::Chat => tr!("ade.chats.title").to_string(),
        Realm::Project => labels::file_name(root),
    }
}

fn chats() -> Option<PathBuf> {
    Some(rikka_dirs::data_home()?.join(CHATS))
}
