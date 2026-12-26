use std::fs::File;
use std::io::Write as _;
use std::path::Path;

use rikka_nt_abi::NtStatus;
use rikka_nt_journal::reason as change;
use rustix::fs::Mode;
use rustix::io::{Errno, Result};

use super::{marks, refused};
use crate::folder_names::Change;
use crate::session::Session;
use rikka_nt_layers::Layers;

fn layers() -> &'static Layers {
    Session::current().volume.layers()
}

fn changing<T>(path: &Path, change: Change, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    let names = Session::current().volume.names();
    let known = names.known(layers(), path);
    let done = operation()?;
    if let Some(known) = known {
        names.follow(known, path, change);
    }
    Ok(done)
}

pub(super) fn adding<T>(path: &Path, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    changing(path, Change::Added, || {
        if layers().is_unchanged(path) {
            return Err(Errno::EXIST);
        }
        layers().prepare(path)?;
        operation()
    })
}

fn removing(path: &Path, operation: impl FnOnce() -> Result<()>) -> Result<()> {
    let journal = &Session::current().change_journal;
    let subject = journal.subject(path);
    changing(path, Change::Removed, operation)?;
    journal.note(subject.as_ref(), change::FILE_DELETE | change::CLOSE);
    Ok(())
}

pub(crate) fn remove_file(path: &Path) -> Result<()> {
    removing(path, || layers().remove_file(path))
}

pub(crate) fn remove_folder(path: &Path) -> Result<()> {
    removing(path, || layers().remove_folder(path))
}

pub(super) fn make_folder(path: &Path) -> Result<()> {
    adding(path, || rustix::fs::mkdir(path, Mode::from_raw_mode(0o777)))
}

pub(crate) fn link(path: &Path, to: &Path) -> Result<()> {
    adding(to, || layers().link(path, to))
}

pub(crate) fn rename(path: &Path, to: &Path) -> Result<()> {
    let journal = &Session::current().change_journal;
    let before = journal.subject(path);
    move_name(path, to)?;
    if before.is_some() {
        journal.note(before.as_ref(), change::RENAME_OLD_NAME);
        let after = journal.subject(to);
        journal.note(after.as_ref(), change::RENAME_NEW_NAME);
        journal.note(after.as_ref(), change::RENAME_NEW_NAME | change::CLOSE);
    }
    Ok(())
}

fn move_name(path: &Path, to: &Path) -> Result<()> {
    if path.parent() != to.parent() {
        return changing(path, Change::Removed, || {
            changing(to, Change::Added, || layers().rename(path, to))
        });
    }
    let names = Session::current().volume.names();
    let known = names.known(layers(), path);
    layers().rename(path, to)?;
    if let Some(known) = known {
        names.follow(known, path, Change::Removed);
        names.follow(known, to, Change::Added);
    }
    Ok(())
}

pub(crate) fn replace_contents(path: &Path, bytes: &[u8]) -> std::result::Result<(), NtStatus> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let fresh = path.with_file_name(name);
    layers().prepare(path).map_err(refused)?;
    let mut file = File::create(&fresh).map_err(|_| NtStatus::ACCESS_DENIED)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_data());
    written.map_err(|_| NtStatus::DISK_FULL)?;
    if let Ok(before) = File::open(layers().actual(path)) {
        marks::copy(&before, &file)?;
    }
    rename(&fresh, path).map_err(refused)
}
