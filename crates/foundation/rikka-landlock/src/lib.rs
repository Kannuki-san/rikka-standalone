//! Keeps a program to the files it is meant to touch, with Linux's Landlock.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use libc::{c_long, c_uint};

const VERSION: c_uint = 1;
const BENEATH_PATH: c_uint = 1;
const EXECUTE: u64 = 1 << 0;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
const REMOVE_AND_MAKE: u64 = 0b1_1111_1111 << 4;
const REMOVE_FOLDER: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_FOLDER: u64 = 1 << 7;
const MAKE_FILE: u64 = 1 << 8;
const TRUNCATE: u64 = 1 << 14;
const TRUNCATE_SINCE: c_long = 3;
const OF_FILES: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;

#[repr(C)]
struct Handled {
    files: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    place: i32,
}

/// What may be done with a file, or with everything in a folder. Nothing here allows running
/// programs or making links and special files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    /// Making and writing files, without reading or removing any.
    Add,
    /// Reading, writing, making and removing.
    Change,
}

impl Access {
    fn rights(self) -> u64 {
        match self {
            Access::Read => READ_FILE | READ_FOLDER,
            Access::Add => WRITE_FILE | MAKE_FILE | TRUNCATE,
            Access::Change => {
                Access::Read.rights()
                    | Access::Add.rights()
                    | MAKE_FOLDER
                    | REMOVE_FILE
                    | REMOVE_FOLDER
            }
        }
    }
}

/// The places that stay open to a program; every other one is closed.
#[derive(Clone, Debug)]
pub struct Landlock {
    handled: u64,
    allowed: Vec<(PathBuf, Access)>,
}

impl Landlock {
    /// Limits reading and changing files.
    #[must_use]
    pub fn new() -> Landlock {
        Landlock {
            handled: READ_FILE | READ_FOLDER | Landlock::against_changes().handled,
            allowed: Vec::new(),
        }
    }

    /// Limits changing files, and leaves every one of them readable.
    #[must_use]
    pub fn against_changes() -> Landlock {
        Landlock {
            handled: EXECUTE | WRITE_FILE | REMOVE_AND_MAKE | TRUNCATE,
            allowed: Vec::new(),
        }
    }

    /// Leaves a place open. One that does not exist when the limits begin stays closed.
    #[must_use]
    pub fn allow(mut self, place: impl Into<PathBuf>, access: Access) -> Landlock {
        self.allowed.push((place.into(), access));
        self
    }

    /// Limits the calling thread and all it starts from here on, for good. Answers `false`, having
    /// limited nothing, when this kernel has no Landlock.
    pub fn apply(&self) -> io::Result<bool> {
        let version = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<Handled>(),
                0,
                VERSION,
            )
        };
        if version < 1 {
            return Ok(false);
        }
        let known = match version >= TRUNCATE_SINCE {
            true => u64::MAX,
            false => !TRUNCATE,
        };
        let handled = Handled {
            files: self.handled & known,
        };
        let made = checked(unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &raw const handled,
                size_of::<Handled>(),
                0,
            )
        })?;
        let rules = unsafe { OwnedFd::from_raw_fd(made as i32) };
        for (place, access) in &self.allowed {
            open(&rules, place, access.rights() & handled.files)?;
        }
        rustix::thread::set_no_new_privs(true)?;
        checked(unsafe { libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) })?;
        Ok(true)
    }
}

impl Default for Landlock {
    fn default() -> Landlock {
        Landlock::new()
    }
}

fn open(rules: &OwnedFd, place: &Path, rights: u64) -> io::Result<()> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(place);
    let place: File = match opened {
        Ok(place) => place,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let allowed = match place.metadata()?.is_dir() {
        true => rights,
        false => rights & OF_FILES,
    };
    if allowed == 0 {
        return Ok(());
    }
    let beneath = Beneath {
        allowed,
        place: place.as_raw_fd(),
    };
    checked(unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            rules.as_raw_fd(),
            BENEATH_PATH,
            &raw const beneath,
            0,
        )
    })
    .map(drop)
}

fn checked(result: c_long) -> io::Result<c_long> {
    match result < 0 {
        true => Err(io::Error::last_os_error()),
        false => Ok(result),
    }
}
