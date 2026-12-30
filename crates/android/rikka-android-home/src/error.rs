use std::io;
use std::path::{Path, PathBuf};

/// Why something could not be done with a person's Android.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to use {}", path.display())]
    File {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to read what was chosen for android")]
    Config(#[from] rikka_file_format::Error),
    #[error("failed to download")]
    Download(#[source] rikka_net::Error),
    #[error("failed to unpack android")]
    Unpack(#[source] rikka_archive::Error),
    #[error("{needed} bytes are needed, {free} are free")]
    Space { needed: u64, free: u64 },
    #[error("failed to understand which google services are offered")]
    Described(#[source] serde_json::Error),
    #[error("no {0} for this computer is offered")]
    NotOffered(&'static str),
    #[error("the offered google services cannot be trusted")]
    Untrusted,
    #[error("cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::File {
            path: path.to_owned(),
            source,
        })
    }
}
