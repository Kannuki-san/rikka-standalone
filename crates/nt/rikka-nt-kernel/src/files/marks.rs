use std::os::fd::AsFd;
use std::path::Path;

use rikka_nt_abi::NtStatus;
pub(crate) use rikka_nt_files::SECURITY;
pub(super) use rikka_nt_files::{MARKS, Marks, REPARSE, STREAM, has_any, marked};
use rustix::fs::{Mode, XattrFlags};
use rustix::io::Errno;

use super::refused;

pub(super) trait Kept: Sized {
    fn of_file(file: impl AsFd) -> Self;
    fn of_path(path: &Path) -> Self;
    fn keep(self, file: impl AsFd) -> Result<(), NtStatus>;
}

impl Kept for Marks {
    fn of_file(file: impl AsFd) -> Self {
        let mut bytes = [0; Self::LEN];
        let len = rustix::fs::fgetxattr(file, MARKS, &mut bytes[..]).unwrap_or_default();
        Self::decode(&bytes[..len])
    }

    fn of_path(path: &Path) -> Self {
        let mut bytes = [0; Self::LEN];
        let len = rustix::fs::getxattr(path, MARKS, &mut bytes[..]).unwrap_or_default();
        Self::decode(&bytes[..len])
    }

    fn keep(self, file: impl AsFd) -> Result<(), NtStatus> {
        if self == Self::default() {
            return Ok(());
        }
        set(file, MARKS, &self.encode())
    }
}

pub(crate) fn get(file: impl AsFd, name: &str) -> Option<Vec<u8>> {
    let mode = rustix::fs::fstat(&file).ok()?.st_mode;
    if !has_any(mode) {
        return None;
    }
    let len = rustix::fs::fgetxattr_query(&file, name).ok()?;
    let mut value = vec![0; len];
    let len = rustix::fs::fgetxattr(&file, name, &mut value[..]).ok()?;
    value.truncate(len);
    Some(value)
}

pub(crate) fn set(file: impl AsFd, name: &str, value: &[u8]) -> Result<(), NtStatus> {
    const OWNER_WRITE: u32 = 0o200;
    let mode_before = rustix::fs::fstat(&file).map_err(refused)?.st_mode;
    if !has_any(mode_before) {
        let mode = Mode::from_raw_mode(marked(mode_before));
        rustix::fs::fchmod(&file, mode).map_err(refused)?;
    }
    let keep = || rustix::fs::fsetxattr(&file, name, value, XattrFlags::empty());
    let kept = match keep() {
        Err(Errno::ACCESS) => {
            let mode = |mode: u32| rustix::fs::fchmod(&file, Mode::from_raw_mode(mode));
            mode(marked(mode_before) | OWNER_WRITE).map_err(refused)?;
            let kept = keep();
            mode(marked(mode_before)).map_err(refused)?;
            kept
        }
        kept => kept,
    };
    kept.map_err(|error| match error {
        Errno::RANGE | Errno::TOOBIG => NtStatus::DISK_FULL,
        error => refused(error),
    })
}

pub(super) fn remove(file: impl AsFd, name: &str) -> Result<(), NtStatus> {
    match rustix::fs::fremovexattr(file, name) {
        Ok(()) | Err(Errno::NODATA) => Ok(()),
        Err(error) => Err(refused(error)),
    }
}

pub(super) fn copy(from: impl AsFd, to: impl AsFd) -> Result<(), NtStatus> {
    for name in [MARKS, SECURITY] {
        if let Some(value) = get(&from, name) {
            set(&to, name, &value)?;
        }
    }
    Ok(())
}

pub(super) fn streams(file: impl AsFd) -> Vec<String> {
    let is_marked = rustix::fs::fstat(&file).is_ok_and(|stat| has_any(stat.st_mode));
    if !is_marked {
        return Vec::new();
    }
    let len = rustix::fs::flistxattr_query(&file).unwrap_or_default();
    let mut names = vec![0; len];
    let len = rustix::fs::flistxattr(&file, &mut names[..]).unwrap_or_default();
    names[..len]
        .split(|byte| *byte == 0)
        .filter_map(|name| str::from_utf8(name).ok()?.strip_prefix(STREAM))
        .map(str::to_owned)
        .collect()
}
