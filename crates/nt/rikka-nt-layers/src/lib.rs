//! A drive whose files lie in two folders: the one programs change, and below
//! it an installed Windows that several drives share and nobody changes.
//!
//! Paths in the kernel are always those of the upper folder. Only what touches
//! files asks where one really is, and has it brought up before it changes. What
//! is gone from the lower folder has a file of its name in a third one.

use rikka_fs::normalized;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_nt_files::{Descriptors, copy_traits};
use rikka_nt_shared::{OnceLock, Private};
use rustix::fs::{AtFlags, CWD, FileType, Timestamps, UTIME_NOW};
use rustix::io::{Errno, Result};

#[derive(Debug)]
struct Base {
    drive: PathBuf,
    removed: PathBuf,
    has_removed: AtomicBool,
    links: Vec<(PathBuf, PathBuf)>,
    descriptors_file: PathBuf,
    descriptors: OnceLock<Option<Descriptors>>,
}

/// Where an installed Windows is that a drive starts with.
#[derive(Clone, Debug)]
pub struct Foundation {
    /// The folder drive C: starts as.
    pub drive: PathBuf,
    /// Who may use its files.
    pub descriptors: PathBuf,
    /// Where to keep what programs delete of it.
    pub removed: PathBuf,
}

#[derive(Debug)]
pub struct Layers {
    top: PathBuf,
    base: Option<Base>,
}

/// One entry of a folder, wherever it lies.
#[derive(Debug)]
pub struct Entry {
    pub name: OsString,
    /// Where it really is.
    pub place: PathBuf,
}

fn errno(error: &io::Error) -> Errno {
    Errno::from_io_error(error).unwrap_or(Errno::IO)
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn find_links(drive: &Path, top: &Path) -> Vec<(PathBuf, PathBuf)> {
    let folders = [PathBuf::new(), PathBuf::from("Users")];
    let mut links = Vec::new();
    for folder in folders {
        let entries = fs::read_dir(drive.join(&folder)).into_iter().flatten();
        for entry in entries.flatten() {
            if let Ok(target) = fs::read_link(entry.path()) {
                let link = top.join(&folder).join(entry.file_name());
                links.push((link, normalized(&top.join(&folder).join(target))));
            }
        }
    }
    links
}

fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut name = to.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.new", rustix::thread::gettid()));
    let fresh = to.with_file_name(name);
    let copied = fs::copy(from, &fresh)
        .and_then(|_| {
            fs::set_permissions(&fresh, fs::Permissions::from_mode(0o644))?;
            copy_traits(from, &fresh)
        })
        .and_then(|()| match fs::hard_link(&fresh, to) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(()),
        });
    let _ = fs::remove_file(&fresh);
    copied
}

impl Layers {
    pub fn new(top: PathBuf, base: Option<Foundation>) -> Self {
        let base = base.map(|base| Base {
            links: find_links(&base.drive, &top),
            drive: base.drive,
            has_removed: AtomicBool::new(base.removed.exists()),
            removed: base.removed,
            descriptors_file: base.descriptors,
            descriptors: OnceLock::new(),
        });
        Self { top, base }
    }

    pub fn top(&self) -> &Path {
        &self.top
    }

    fn below(&self, path: &Path) -> Option<PathBuf> {
        let base = self.base.as_ref()?;
        let relative = path.strip_prefix(&self.top).ok()?;
        let place = base.drive.join(relative);
        if !is_there(&place) {
            return None;
        }
        let is_gone = base.has_removed.load(Ordering::Acquire)
            && match fs::symlink_metadata(base.removed.join(relative)) {
                Ok(mark) => mark.is_file(),
                Err(error) => error.kind() == io::ErrorKind::NotADirectory,
            };
        (!is_gone).then_some(place)
    }

    /// Goes around links of the lower folder on the way to a file, as what they
    /// lead to may be in either.
    pub fn direct<'a>(&self, path: &'a Path) -> Cow<'a, Path> {
        let links = self.base.iter().flat_map(|base| &base.links);
        for (link, target) in links {
            if let Ok(rest) = path.strip_prefix(link)
                && !rest.as_os_str().is_empty()
            {
                return target.join(rest).into();
            }
        }
        path.into()
    }

    /// The folder a link to one on the drive leads to, or the folder itself.
    pub fn followed(&self, folder: &Path) -> PathBuf {
        let Some(base) = &self.base else {
            return folder.to_owned();
        };
        if let Some((_, target)) = base.links.iter().find(|(link, _)| link == folder) {
            return target.clone();
        }
        let Ok(target) = fs::read_link(folder) else {
            return folder.to_owned();
        };
        let target = normalized(&folder.parent().unwrap_or(&self.top).join(target));
        if target.starts_with(&self.top) {
            target
        } else {
            folder.to_owned()
        }
    }

    /// Where a file really is. One that does not exist is where it would be
    /// made.
    pub fn actual<'a>(&self, path: &'a Path) -> Cow<'a, Path> {
        if self.base.is_none() || !path.starts_with(&self.top) {
            return path.into();
        }
        match fs::symlink_metadata(path) {
            Ok(found) if !found.is_symlink() || path.exists() => path.into(),
            Ok(_) => {
                let target = self.followed(path);
                self.below(&target).map_or(path.into(), Cow::Owned)
            }
            Err(_) => self.below(path).map_or(path.into(), Cow::Owned),
        }
    }

    /// The path the kernel knows a file by that really is at `place`.
    pub fn known_as(&self, place: PathBuf) -> PathBuf {
        let base = self.base.as_ref();
        match base.and_then(|base| place.strip_prefix(&base.drive).ok()) {
            Some(relative) => self.top.join(relative),
            None => place,
        }
    }

    pub fn exists(&self, path: &Path) -> bool {
        is_there(path) || self.below(path).is_some()
    }

    pub fn is_directory(&self, path: &Path) -> bool {
        self.actual(path).is_dir()
    }

    /// Whether the installed Windows has a file, which may have changed since.
    pub fn was_there(&self, path: &Path) -> bool {
        self.below(path).is_some()
    }

    /// Whether there is a lower folder, which tells what came later.
    #[must_use]
    pub fn has_base(&self) -> bool {
        self.base.is_some()
    }

    /// Whether a file is only in the lower folder.
    pub fn is_unchanged(&self, path: &Path) -> bool {
        self.base.is_some() && !is_there(path) && self.below(path).is_some()
    }

    /// What a folder holds in both places.
    pub fn entries(&self, folder: &Path) -> io::Result<Vec<Entry>> {
        let read = |place: &Path| -> io::Result<Vec<Entry>> {
            let entries = fs::read_dir(place)?.flatten().map(|entry| Entry {
                name: entry.file_name(),
                place: entry.path(),
            });
            Ok(entries.collect())
        };
        let folder = self.followed(folder);
        let Some(below) = self.below(&folder) else {
            return read(&folder);
        };
        let mut entries = BTreeMap::new();
        for entry in read(&below)? {
            if self.below(&folder.join(&entry.name)).is_some() {
                entries.insert(entry.name, entry.place);
            }
        }
        for entry in read(&folder).unwrap_or_default() {
            entries.insert(entry.name, entry.place);
        }
        let entries = entries.into_iter();
        Ok(entries.map(|(name, place)| Entry { name, place }).collect())
    }

    /// The folders that make up one, the upper first.
    pub fn places(&self, folder: &Path) -> Vec<PathBuf> {
        let below = self.below(folder);
        let top = folder.is_dir().then(|| folder.to_owned());
        top.into_iter().chain(below).collect()
    }

    /// Makes the folders above a file that are only below.
    pub fn prepare(&self, path: &Path) -> Result<()> {
        match path.parent() {
            Some(folder) if self.is_unchanged(folder) => self.bring_up(folder),
            _ => Ok(()),
        }
    }

    /// Has a file or folder that is only below in the upper folder too, so that
    /// it can change. What is in a folder stays below.
    pub fn bring_up(&self, path: &Path) -> Result<()> {
        if self.base.is_none() || is_there(path) {
            return Ok(());
        }
        let Some(below) = self.below(path) else {
            return Ok(());
        };
        self.prepare(path)?;
        let kind = fs::symlink_metadata(&below).map_err(|error| errno(&error))?;
        let brought = match FileType::from_raw_mode(kind.mode()) {
            FileType::Symlink => {
                fs::read_link(&below).and_then(|target| std::os::unix::fs::symlink(target, path))
            }
            FileType::Directory => fs::create_dir(path).and_then(|()| copy_traits(&below, path)),
            _ => copy_file(&below, path),
        };
        match brought {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(errno(&error)),
            _ => Ok(()),
        }
    }

    fn bring_up_whole(&self, path: &Path) -> Result<()> {
        self.bring_up(path)?;
        let is_folder = fs::symlink_metadata(path).is_ok_and(|found| found.is_dir());
        if !is_folder || self.below(path).is_none() {
            return Ok(());
        }
        for entry in self.entries(path).map_err(|error| errno(&error))? {
            self.bring_up_whole(&path.join(entry.name))?;
        }
        Ok(())
    }

    fn hide(&self, path: &Path) -> Result<()> {
        let Some(base) = &self.base else {
            return Ok(());
        };
        if self.below(path).is_none() {
            return Ok(());
        }
        let Ok(relative) = path.strip_prefix(&self.top) else {
            return Ok(());
        };
        let mark = base.removed.join(relative);
        let marked = mark
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                if mark.is_dir() {
                    fs::remove_dir_all(&mark)?;
                }
                fs::write(&mark, [])
            });
        marked.map_err(|error| errno(&error))?;
        base.has_removed.store(true, Ordering::Release);
        self.prepare(path)?;
        let now = rustix::fs::Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_NOW,
        };
        let times = Timestamps {
            last_access: now,
            last_modification: now,
        };
        let folder = path.parent().unwrap_or(&self.top);
        rustix::fs::utimensat(CWD, folder, &times, AtFlags::empty())
    }

    pub fn remove_file(&self, path: &Path) -> Result<()> {
        if self.is_unchanged(path) {
            return self.hide(path);
        }
        rustix::fs::unlink(path)?;
        self.hide(path)
    }

    pub fn remove_folder(&self, path: &Path) -> Result<()> {
        if self.below(path).is_some() {
            if !self.is_directory(path) {
                return Err(Errno::NOTDIR);
            }
            let entries = self.entries(path).map_err(|error| errno(&error))?;
            if !entries.is_empty() {
                return Err(Errno::NOTEMPTY);
            }
        }
        if !self.is_unchanged(path) {
            rustix::fs::rmdir(path)?;
        }
        self.hide(path)
    }

    pub fn rename(&self, path: &Path, to: &Path) -> Result<()> {
        self.bring_up_whole(path)?;
        self.prepare(to)?;
        rustix::fs::rename(path, to)?;
        self.hide(path)
    }

    pub fn link(&self, path: &Path, to: &Path) -> Result<()> {
        self.bring_up(path)?;
        rustix::fs::link(path, to)
    }

    /// The descriptor of who may use a file since Windows was installed.
    pub fn descriptor(&self, path: &Path) -> Option<Vec<u8>> {
        let base = self.base.as_ref()?;
        self.below(path)?;
        let descriptors = base.descriptors.get_or_init(|| {
            let _shared = Private::leave();
            Descriptors::load(&base.descriptors_file)
                .inspect_err(|error| tracing::warn!(%error, "failed to read descriptors"))
                .ok()
        });
        let relative = path.strip_prefix(&self.top).ok()?.to_str()?;
        let relative = relative.replace('/', "\\");
        descriptors.as_ref()?.find(&relative).map(<[u8]>::to_vec)
    }
}
