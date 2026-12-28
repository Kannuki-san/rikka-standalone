use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Windows {0} is not installed")]
    NoBase(String),
    #[error("no Windows is installed")]
    NotInstalled,
    #[error("Windows programs are running")]
    Running,
    #[error("failed to read the registry: {0}")]
    Registry(#[from] rikka_nt_hive::Error),
    #[error("failed to make an icon: {0}")]
    Icon(#[from] rikka_image::Error),
    #[error("failed to use {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Record(#[from] rikka_file_format::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })
    }
}
