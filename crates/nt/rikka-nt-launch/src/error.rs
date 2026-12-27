use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the folders of the person are unknown")]
    NoHome,
    #[error("there is no program {0}")]
    NoProgram(String),
    #[error("{0} is missing")]
    Missing(String),
    #[error("no program opens addresses of {0}")]
    NoOpener(String),
    #[error("Windows failed to start for the first time")]
    Preparation,
    #[error(transparent)]
    Home(#[from] rikka_nt_home::Error),
    #[error("failed to download {name}: {source}")]
    Download {
        name: &'static str,
        #[source]
        source: rikka_net::Error,
    },
    #[error("{name} was not installed: its installer ended with {code}")]
    Installer { name: &'static str, code: i32 },
    #[error("failed to start the program: {0}")]
    Spawn(#[source] io::Error),
    #[error("failed to record the run: {0}")]
    Record(#[from] rikka_file_format::Error),
    #[error("failed to use {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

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
