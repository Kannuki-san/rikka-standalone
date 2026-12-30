use std::io;
use std::path::PathBuf;

use rikka_nt_abi::NtStatus;

/// Why a Windows program could not be started.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("{path} is not a usable image: {source}")]
    Image {
        path: PathBuf,
        source: rikka_nt_image::Error,
    },
    #[error("{path} is not a usable registry hive: {source}")]
    Hive {
        path: PathBuf,
        source: rikka_nt_hive::Error,
    },
    #[error("{0} is not a usable code page")]
    CodePage(PathBuf),
    #[error("registry has no usable {0}")]
    Setting(&'static str),
    #[error("{0} is missing from the Windows files")]
    Missing(PathBuf),
    #[error("{image} does not export {name}")]
    Export {
        image: &'static str,
        name: &'static str,
    },
    #[error("failed to find the shared libraries of {path}: {source}")]
    Assembly {
        path: PathBuf,
        source: rikka_nt_assembly::Error,
    },
    #[error("failed to prepare process: {0}")]
    Host(#[from] io::Error),
    #[error("failed to prepare address space: {0}")]
    Memory(#[from] NtStatus),
    #[error("a program already runs in this process")]
    AlreadyRunning,
    #[error("session refused program: {0}")]
    Refused(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
