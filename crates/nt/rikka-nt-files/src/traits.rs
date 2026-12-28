use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;

use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, XattrFlags};

use crate::{MARKS, REPARSE, SECURITY, STREAM, has_any};

/// Gives a file or folder what another one has besides contents.
pub fn copy_traits(from: &Path, to: &Path) -> io::Result<()> {
    let metadata = fs::metadata(from)?;
    if has_any(metadata.mode()) {
        let mut names = vec![0; rustix::fs::listxattr_query(from)?];
        let len = rustix::fs::listxattr(from, &mut names[..])?;
        let names = names[..len].split(|byte| *byte == 0);
        for name in names.filter_map(|name| str::from_utf8(name).ok()) {
            if ![MARKS, SECURITY, REPARSE].contains(&name) && !name.starts_with(STREAM) {
                continue;
            }
            let mut value = vec![0; rustix::fs::getxattr_query(from, name)?];
            let len = rustix::fs::getxattr(from, name, &mut value[..])?;
            rustix::fs::setxattr(to, name, &value[..len], XattrFlags::empty())?;
        }
    }
    fs::set_permissions(to, fs::Permissions::from_mode(metadata.mode() & 0o7777))?;
    let time = |tv_sec, tv_nsec| Timespec { tv_sec, tv_nsec };
    let times = Timestamps {
        last_access: time(metadata.atime(), metadata.atime_nsec()),
        last_modification: time(metadata.mtime(), metadata.mtime_nsec()),
    };
    Ok(rustix::fs::utimensat(CWD, to, &times, AtFlags::empty())?)
}
