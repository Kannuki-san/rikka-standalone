use std::path::PathBuf;

use crate::digest::Digest;
use crate::json::JsonError;
use crate::validate::Report;

/// Why a document cannot be read, saved or changed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Container(#[from] rikka_strict_zip::Error),
    #[error("model.json is refused: {0}")]
    Envelope(#[from] rikka_file_format::Error),
    #[error("{entry} is refused: {source}")]
    Json { entry: String, source: JsonError },
    #[error("{entry} is refused: {reason}")]
    Entry { entry: String, reason: String },
    #[error("the model contradicts itself: {0}")]
    Invalid(Report),
    #[error("{path} was changed by someone else since it was opened")]
    Changed { path: PathBuf },
    #[error("{path} did not read back as it was written: {actual} instead of {expected}")]
    Unfaithful {
        path: PathBuf,
        expected: Digest,
        actual: Digest,
    },
    #[error("outfit \"{0}\" does not exist")]
    NoOutfit(String),
    #[error("nothing of the model is left")]
    NothingLeft,
}

impl Error {
    /// Whether a file is refused for its contents, so that [`Salvaged`](crate::Salvaged) may
    /// still find something in it.
    #[must_use]
    pub fn is_damage(&self) -> bool {
        match self {
            Self::Container(error) => !matches!(error, rikka_strict_zip::Error::Io(_)),
            Self::Envelope(error) => matches!(error, rikka_file_format::Error::Json { .. }),
            Self::Json { .. } | Self::Entry { .. } | Self::Invalid(_) => true,
            Self::Read { .. }
            | Self::Write { .. }
            | Self::Changed { .. }
            | Self::Unfaithful { .. }
            | Self::NoOutfit(_)
            | Self::NothingLeft => false,
        }
    }

    pub(crate) fn entry(entry: &str, reason: impl Into<String>) -> Error {
        Error::Entry {
            entry: entry.to_owned(),
            reason: reason.into(),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
