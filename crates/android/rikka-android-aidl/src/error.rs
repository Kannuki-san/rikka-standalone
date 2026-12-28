use std::io;
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {0}")]
    Read(PathBuf, #[source] io::Error),
    #[error("failed to parse {0}: {1}")]
    File(PathBuf, Box<Error>),
    #[error("line {line} has unexpected {found}")]
    Unexpected { line: usize, found: String },
    #[error("text ends early")]
    End,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
