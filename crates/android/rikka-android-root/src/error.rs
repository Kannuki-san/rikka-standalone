use std::io;
use std::path::PathBuf;

/// Why the place for programs cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} gives this person too few subordinate ids")]
    Identities(&'static str),
    #[error("failed to read {0}")]
    Read(PathBuf, #[source] io::Error),
    #[error("failed to separate from the rest of the system")]
    Namespaces(#[source] io::Error),
    #[error("{0} refused to map ids")]
    Map(&'static str),
    #[error("failed to start {0}")]
    Start(&'static str, #[source] io::Error),
    #[error("failed to mount {0}")]
    Mount(PathBuf, #[source] io::Error),
    #[error("failed to create {0}")]
    Create(PathBuf, #[source] io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
