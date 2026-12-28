use std::os::fd::AsFd;
use std::path::Path;

use rikka_nt_abi::NtStatus;
pub(crate) use rikka_nt_files::flag;
use rustix::fs::{AtFlags, CWD, FileType, Mode, Statx, StatxFlags, StatxTimestamp};

use super::marks::{self, Kept as _, Marks};
use super::refused;
use super::reparse::{self, Link};
use crate::session::Session;
use crate::shared_data::UNIX_EPOCH_IN_TICKS;

const TICKS_PER_SECOND: i64 = 10_000_000;
const OWNER_WRITE: u32 = 0o200;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Attributes {
    pub(crate) created: i64,
    pub(crate) accessed: i64,
    pub(crate) written: i64,
    pub(crate) changed: i64,
    pub(crate) len: u64,
    pub(crate) allocated: u64,
    pub(crate) flags: u32,
    pub(crate) tag: u32,
    pub(crate) links: u32,
    pub(crate) index: u64,
    pub(crate) volume: u64,
}

fn wanted() -> StatxFlags {
    StatxFlags::BASIC_STATS | StatxFlags::BTIME
}

fn is_hidden_by_name(path: &Path) -> bool {
    let name = path.file_name();
    name.is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
        && !path.starts_with(Session::current().volume.root())
}

fn usual_flags(mode: u32, path: &Path) -> u32 {
    let is_directory = FileType::from_raw_mode(mode) == FileType::Directory;
    let flags = if is_directory {
        0
    } else if mode & OWNER_WRITE == 0 {
        flag::ARCHIVE | flag::READ_ONLY
    } else {
        flag::ARCHIVE
    };
    if is_hidden_by_name(path) {
        flags | flag::HIDDEN
    } else {
        flags
    }
}

impl Attributes {
    fn new(stat: &Statx, path: &Path, marks: Marks) -> Self {
        let time = |time: StatxTimestamp| {
            time.tv_sec * TICKS_PER_SECOND + i64::from(time.tv_nsec) / 100 + UNIX_EPOCH_IN_TICKS
        };
        let written = time(stat.stx_mtime);
        let changed = time(stat.stx_ctime);
        let is_known = stat.stx_mask & StatxFlags::BTIME.bits() != 0;
        let born = if is_known {
            time(stat.stx_btime)
        } else {
            written.min(changed)
        };
        let mode = stat.stx_mode.into();
        let is_directory = FileType::from_raw_mode(mode) == FileType::Directory;
        let usual = usual_flags(mode, path);
        let mut flags = match marks.flags {
            Some(flags) if is_directory => flags,
            Some(flags) => flags & !flag::READ_ONLY | usual & flag::READ_ONLY,
            None => usual,
        };
        if is_directory {
            flags |= flag::DIRECTORY;
        }
        Self {
            created: marks.created.unwrap_or(born),
            accessed: time(stat.stx_atime),
            written,
            changed,
            len: if is_directory { 0 } else { stat.stx_size },
            allocated: if is_directory {
                0
            } else {
                stat.stx_blocks * 512
            },
            flags: if flags == 0 { flag::NORMAL } else { flags },
            tag: 0,
            links: stat.stx_nlink,
            index: stat.stx_ino,
            volume: rustix::fs::makedev(stat.stx_dev_major, stat.stx_dev_minor),
        }
    }

    fn leading(mut self, tag: u32) -> Self {
        self.flags = self.flags & !flag::NORMAL | flag::REPARSE_POINT;
        self.tag = tag;
        self
    }

    pub(crate) fn of_file(file: impl AsFd, path: &Path) -> Result<Self, NtStatus> {
        let stat = rustix::fs::statx(&file, c"", AtFlags::EMPTY_PATH, wanted()).map_err(refused)?;
        if !marks::has_any(stat.stx_mode.into()) {
            return Ok(Self::new(&stat, path, Marks::default()));
        }
        let attributes = Self::new(&stat, path, Marks::of_file(&file));
        Ok(match marks::get(&file, marks::REPARSE) {
            Some(data) => attributes.leading(reparse::tag_of(&data)),
            None => attributes,
        })
    }

    pub(crate) fn of_target(path: &Path) -> Result<Self, NtStatus> {
        let place = Session::current().volume.layers().actual(path);
        let stat = rustix::fs::statx(CWD, &*place, AtFlags::empty(), wanted());
        Ok(Self::of_marked(&stat.map_err(refused)?, path, &place))
    }

    fn of_marked(stat: &Statx, path: &Path, place: &Path) -> Self {
        if !marks::has_any(stat.stx_mode.into()) {
            return Self::new(stat, path, Marks::default());
        }
        let attributes = Self::new(stat, path, Marks::of_path(place));
        match reparse::data_at(path) {
            Some(data) => attributes.leading(reparse::tag_of(&data)),
            None => attributes,
        }
    }

    pub(crate) fn of_path(path: &Path) -> Result<Self, NtStatus> {
        Self::of_place(path, &Session::current().volume.layers().actual(path))
    }

    pub(super) fn of_place(path: &Path, place: &Path) -> Result<Self, NtStatus> {
        let stat = rustix::fs::statx(CWD, place, AtFlags::SYMLINK_NOFOLLOW, wanted());
        let stat = stat.map_err(refused)?;
        if FileType::from_raw_mode(stat.stx_mode.into()) != FileType::Symlink {
            return Ok(Self::of_marked(&stat, path, place));
        }
        let Some(link) = Link::at(path) else {
            return Self::of_target(path);
        };
        let mut attributes = Self::new(&stat, path, Marks::default());
        attributes.flags = if link.is_directory() {
            flag::DIRECTORY
        } else {
            flag::ARCHIVE
        };
        attributes.len = 0;
        Ok(attributes.leading(link.tag()))
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.flags & flag::READ_ONLY != 0
    }

    pub(crate) fn is_directory(&self) -> bool {
        self.flags & flag::DIRECTORY != 0
    }
}

pub(super) fn mode_of(flags: u32) -> Mode {
    const FOR_ALL: u32 = 0o666;
    const READS: u32 = 0o444;
    Mode::from_raw_mode(if flags & flag::READ_ONLY != 0 {
        READS
    } else {
        FOR_ALL
    })
}

pub(super) fn mark_new(file: impl AsFd, path: &Path, flags: u32) -> Result<(), NtStatus> {
    let stat = rustix::fs::fstat(&file).map_err(refused)?;
    let is_directory = FileType::from_raw_mode(stat.st_mode) == FileType::Directory;
    let own = if is_directory { 0 } else { flag::ARCHIVE };
    let flags = flags & flag::SETTABLE | own;
    if flags == usual_flags(stat.st_mode, path) {
        return Ok(());
    }
    let marks = Marks {
        flags: Some(flags),
        created: None,
    };
    marks.keep(file)
}

pub(crate) fn mark(
    file: impl AsFd,
    path: &Path,
    flags: Option<u32>,
    created: Option<i64>,
) -> Result<(), NtStatus> {
    const WRITES: u32 = 0o222;
    let stat = rustix::fs::fstat(&file).map_err(refused)?;
    let mut mode = stat.st_mode;
    let is_directory = FileType::from_raw_mode(mode) == FileType::Directory;
    let before = if marks::has_any(mode) {
        Marks::of_file(&file)
    } else {
        Marks::default()
    };
    if let Some(flags) = flags
        && !is_directory
    {
        mode = if flags & flag::READ_ONLY != 0 {
            mode & !WRITES
        } else {
            mode | OWNER_WRITE
        };
    }
    let marks = Marks {
        flags: match flags.map(|flags| flags & flag::SETTABLE) {
            Some(flags) if before.flags.is_none() && flags == usual_flags(mode, path) => None,
            Some(flags) => Some(flags | before.flags.unwrap_or_default() & flag::SPARSE),
            None => before.flags,
        },
        created: created.or(before.created),
    };
    if marks != before {
        marks.keep(&file)?;
        mode = marks::marked(mode);
    }
    if (mode ^ stat.st_mode) & WRITES == 0 {
        return Ok(());
    }
    rustix::fs::fchmod(&file, Mode::from_raw_mode(mode)).map_err(refused)
}

pub(crate) fn mark_sparse(file: impl AsFd, path: &Path, is_sparse: bool) -> Result<(), NtStatus> {
    let flags = Attributes::of_file(&file, path)?.flags & flag::SETTABLE;
    let marks = Marks {
        flags: Some(if is_sparse {
            flags | flag::SPARSE
        } else {
            flags
        }),
        ..Marks::of_file(&file)
    };
    marks.keep(file)
}
