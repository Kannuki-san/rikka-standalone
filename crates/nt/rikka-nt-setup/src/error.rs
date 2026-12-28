use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to download Windows: {0}")]
    Download(#[from] rikka_net::Error),
    #[error("the server has another Windows than the one asked for")]
    Changed,
    #[error("Windows comes without the edition programs need")]
    NoEdition,
    #[error("{needed} bytes are needed, {free} are free")]
    Space { needed: u64, free: u64 },
    #[error("this Windows is already installed")]
    Installed,
    #[error("this Windows is being installed")]
    Busy,
    #[error(transparent)]
    Image(rikka_wim::Error),
    #[error(transparent)]
    Base(#[from] rikka_nt_home::Error),
    #[error("failed to use {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cancelled")]
    Cancelled,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<rikka_wim::Error> for Error {
    fn from(error: rikka_wim::Error) -> Self {
        let rikka_wim::Error::Read(source) = error else {
            return Self::Image(error);
        };
        match source.downcast::<rikka_net::Error>() {
            Ok(rikka_net::Error::Cancelled) => Self::Cancelled,
            Ok(error) => Self::Download(error),
            Err(source) => Self::Image(rikka_wim::Error::Read(source)),
        }
    }
}

pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T, E: Into<io::Error>> At<T> for std::result::Result<T, E> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.to_owned(),
            source: source.into(),
        })
    }
}
