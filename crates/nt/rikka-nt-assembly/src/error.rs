use std::io;
use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("manifest has no assembly")]
    NoAssembly,
    #[error("assembly identity without a name")]
    NoName,
    #[error("invalid version {0:?}")]
    Version(String),
    #[error("assembly {0} is not installed")]
    NotInstalled(String),
    #[error("failed to read {path}: {source}", path = path.display())]
    Read { path: PathBuf, source: io::Error },
}
