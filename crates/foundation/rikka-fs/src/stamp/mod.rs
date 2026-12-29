#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
use std::time::SystemTime;

#[cfg(unix)]
use unix::number;
#[cfg(windows)]
use windows::number;

/// What a file looked like at one moment, to notice later that it was written to or that another
/// one was put in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    number: Option<u64>,
    modified: Option<SystemTime>,
    bytes: u64,
}

impl Stamp {
    /// Nothing when there is no file.
    pub fn of(path: &Path) -> io::Result<Option<Stamp>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(Some(Stamp::from(&metadata))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl From<&Metadata> for Stamp {
    fn from(metadata: &Metadata) -> Stamp {
        Stamp {
            number: number(metadata),
            modified: metadata.modified().ok(),
            bytes: metadata.len(),
        }
    }
}
