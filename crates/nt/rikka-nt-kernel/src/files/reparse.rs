use std::ffi::OsString;
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Component, Path, PathBuf};

use rikka_nt_abi::NtStatus;
use rustix::fs::{Mode, OFlags};

use super::locate::{Location, locate};
use super::{entries, marks, refused};
use crate::objects::Name;
use crate::session::Session;
use crate::text::{from_utf16_bytes, to_utf16_bytes};
use crate::volume::Volume;
use rikka_fs::normalized;

const SYMBOLIC_LINK: u32 = 0xa000_000c;
const MOUNT_POINT: u32 = 0xa000_0003;
const HEADER_LEN: usize = 8;
const NOT_A_REPARSE_POINT: NtStatus = NtStatus(0xc000_0275);
const TAG_MISMATCH: NtStatus = NtStatus(0xc000_0277);
const DATA_INVALID: NtStatus = NtStatus(0xc000_0278);
const DOS_NAMES: &str = "\\??\\";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    ToFile,
    ToDirectory,
    Junction,
}

#[derive(Debug)]
pub(crate) struct Link {
    kind: Kind,
    target: PathBuf,
}

fn way(from: &Path, to: &Path) -> PathBuf {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(from, to)| from == to)
        .count();
    let up = from.components().skip(shared).map(|_| Component::ParentDir);
    let way: PathBuf = up.chain(to.components().skip(shared)).collect();
    if way.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        way
    }
}

impl Link {
    pub(crate) fn at(path: &Path) -> Option<Self> {
        let layers = Session::current().volume.layers();
        let text = rustix::fs::readlink(&*layers.actual(path), Vec::new()).ok()?;
        let text = text.into_bytes();
        let root = layers.top();
        let parent = path.parent().unwrap_or(Path::new("/"));
        if path.starts_with(root) {
            let target = Path::new(std::ffi::OsStr::from_bytes(&text));
            if !normalized(&parent.join(target)).starts_with(root) {
                return None;
            }
        }
        let (kind, text) = match text.as_slice() {
            [text @ .., b'/', b'.'] => (Kind::Junction, text),
            [text @ .., b'/'] => (Kind::ToDirectory, text),
            text if layers.is_directory(path) => (Kind::ToDirectory, text),
            text => (Kind::ToFile, text),
        };
        Some(Self {
            kind,
            target: PathBuf::from(OsString::from_vec(text.to_vec())),
        })
    }

    pub(crate) fn is_directory(&self) -> bool {
        self.kind != Kind::ToFile
    }

    pub(crate) fn tag(&self) -> u32 {
        match self.kind {
            Kind::Junction => MOUNT_POINT,
            Kind::ToFile | Kind::ToDirectory => SYMBOLIC_LINK,
        }
    }

    fn describe(&self, path: &Path) -> Vec<u8> {
        const IS_RELATIVE: u32 = 1;
        let is_relative = self.kind != Kind::Junction && self.target.is_relative();
        let shown = if is_relative {
            self.target.to_string_lossy().replace('/', "\\")
        } else {
            let parent = path.parent().unwrap_or(Path::new("/"));
            Session::current().dos_path(&normalized(&parent.join(&self.target)))
        };
        let real = if is_relative {
            shown.clone()
        } else {
            format!("{DOS_NAMES}{shown}")
        };
        let (real, shown) = (to_utf16_bytes(&real), to_utf16_bytes(&shown));
        let (real_len, shown_len) = (real.len() as u16, shown.len() as u16);
        let end = [0; 2];
        let mut data = Vec::new();
        for number in [0, real_len, real_len + 2, shown_len] {
            data.extend(number.to_le_bytes());
        }
        if self.kind != Kind::Junction {
            data.extend(
                u32::from(is_relative)
                    .wrapping_mul(IS_RELATIVE)
                    .to_le_bytes(),
            );
        }
        for part in [&real[..], &end, &shown, &end] {
            data.extend(part);
        }
        let mut described = self.tag().to_le_bytes().to_vec();
        described.extend((data.len() as u16).to_le_bytes());
        described.extend(end);
        described.extend(data);
        described
    }

    fn read(data: &[u8], path: &Path, is_directory: bool) -> Result<Self, NtStatus> {
        const IS_RELATIVE: u8 = 1;
        let is_junction = tag_of(data) == MOUNT_POINT;
        let body = data.get(HEADER_LEN..).ok_or(DATA_INVALID)?;
        let text_at = if is_junction { 8 } else { 12 };
        let &[o0, o1, l0, l1, ..] = body else {
            return Err(DATA_INVALID);
        };
        let start = text_at + usize::from(u16::from_le_bytes([o0, o1]));
        let len = usize::from(u16::from_le_bytes([l0, l1]));
        let text = from_utf16_bytes(body.get(start..start + len).ok_or(DATA_INVALID)?)?;
        let parent = path.parent().unwrap_or(Path::new("/"));
        let kind = match (is_junction, is_directory) {
            (true, _) => Kind::Junction,
            (false, true) => Kind::ToDirectory,
            (false, false) => Kind::ToFile,
        };
        if !is_junction && body[8] & IS_RELATIVE != 0 && !text.starts_with('\\') {
            let found = Volume::new(parent).resolve(&text);
            let target = if text.split('\\').any(|part| part == "..") {
                PathBuf::from(text.replace('\\', "/"))
            } else {
                way(parent, &found)
            };
            return Ok(Self { kind, target });
        }
        let name = Name {
            root: None,
            path: if text.starts_with(DOS_NAMES) {
                text
            } else {
                format!("{DOS_NAMES}{text}")
            },
            attributes: 0,
        };
        let Location::Disk { path: found, .. } = locate(&name)? else {
            return Err(DATA_INVALID);
        };
        let root = Session::current().volume.root();
        let target = if is_junction && path.starts_with(root) && found.starts_with(root) {
            way(parent, &found)
        } else {
            found
        };
        Ok(Self { kind, target })
    }

    fn put(&self, path: &Path, is_directory: bool) -> Result<(), NtStatus> {
        let mut text = self.target.clone().into_os_string();
        match self.kind {
            Kind::ToFile => {}
            Kind::ToDirectory => text.push("/"),
            Kind::Junction => text.push("/."),
        }
        if is_directory {
            entries::remove_folder(path).map_err(refused)?;
        } else {
            entries::remove_file(path).map_err(refused)?;
        }
        entries::adding(path, || rustix::fs::symlink(text.as_os_str(), path)).map_err(refused)
    }
}

pub(super) fn tag_of(data: &[u8]) -> u32 {
    let tag = data.first_chunk().copied();
    u32::from_le_bytes(tag.unwrap_or_default())
}

pub(super) fn data_at(path: &Path) -> Option<Vec<u8>> {
    let place = Session::current().volume.layers().actual(path);
    marks::get(std::fs::File::open(place).ok()?, marks::REPARSE)
}

pub(crate) fn describe(file: impl AsFd, path: &Path) -> Result<Vec<u8>, NtStatus> {
    match Link::at(path) {
        Some(link) => Ok(link.describe(path)),
        None => marks::get(file, marks::REPARSE).ok_or(NOT_A_REPARSE_POINT),
    }
}

pub(crate) fn attach(
    file: impl AsFd,
    path: &Path,
    is_directory: bool,
    data: &[u8],
) -> Result<bool, NtStatus> {
    if data.len() < HEADER_LEN {
        return Err(DATA_INVALID);
    }
    if !matches!(tag_of(data), SYMBOLIC_LINK | MOUNT_POINT) {
        marks::set(file, marks::REPARSE, data)?;
        return Ok(false);
    }
    Link::read(data, path, is_directory)?.put(path, is_directory)?;
    Ok(true)
}

pub(crate) fn detach(file: impl AsFd, path: &Path, data: &[u8]) -> Result<(), NtStatus> {
    let Some(link) = Link::at(path) else {
        let known = marks::get(&file, marks::REPARSE).ok_or(NOT_A_REPARSE_POINT)?;
        if tag_of(&known) != tag_of(data) {
            return Err(TAG_MISMATCH);
        }
        return marks::remove(file, marks::REPARSE);
    };
    if link.tag() != tag_of(data) {
        return Err(TAG_MISMATCH);
    }
    entries::remove_file(path).map_err(refused)?;
    let made = if link.is_directory() {
        entries::make_folder(path)
    } else {
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mode = Mode::from_raw_mode(0o666);
        entries::adding(path, || rustix::fs::open(path, flags, mode)).map(drop)
    };
    made.map_err(refused)
}
