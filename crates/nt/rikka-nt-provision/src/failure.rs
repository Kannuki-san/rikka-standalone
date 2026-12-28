use rikka_nt_setup::Error;

/// Why there is no Windows.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("failed to download Windows")]
    Download,
    /// Microsoft has another file there than the one Rikka knows.
    #[error("the server has another Windows than the one asked for")]
    Changed,
    #[error("{needed} bytes are needed, {free} are free")]
    Space { needed: u64, free: u64 },
    #[error("Windows is being installed already")]
    Busy,
    #[error("cancelled")]
    Cancelled,
    #[error("not allowed to install Windows for this machine")]
    Refused,
    #[error("{0}")]
    Other(String),
}

impl From<&Error> for Failure {
    fn from(error: &Error) -> Self {
        match error {
            Error::Download(source) => {
                tracing::warn!(%source, "failed to download Windows");
                Self::Download
            }
            Error::Changed => Self::Changed,
            Error::Space { needed, free } => Self::Space {
                needed: *needed,
                free: *free,
            },
            Error::Busy => Self::Busy,
            Error::Cancelled => Self::Cancelled,
            error => Self::Other(error.to_string()),
        }
    }
}
