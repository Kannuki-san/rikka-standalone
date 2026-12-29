use std::io;

/// Why a file is no app this device can take.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read package")]
    Archive(#[from] rikka_archive::Error),
    #[error("failed to read package")]
    Read(#[from] io::Error),
    #[error("package has no {0}")]
    Missing(&'static str),
    #[error("package has a broken {0}")]
    Broken(&'static str),
    #[error("files belong to different apps")]
    Mixed,
    #[error("package is not signed")]
    Unsigned,
    #[error("package was changed after it was signed")]
    Signature,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
