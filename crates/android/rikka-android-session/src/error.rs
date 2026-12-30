use std::io;

/// Why the session did not do what it was asked for.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("android is not installed")]
    NotInstalled,
    #[error(transparent)]
    Home(#[from] rikka_android_home::Error),
    #[error("google services of the other kind are installed, remove them first")]
    OtherEdition,
    #[error("failed to start android")]
    Start(#[from] rikka_open::Error),
    #[error("android ended")]
    Ended,
    #[error("failed to talk to android")]
    Socket(#[from] io::Error),
    #[error("android answered something else")]
    Answer(#[from] serde_json::Error),
    /// In the words of the session.
    #[error("{0}")]
    Refused(String),
}

pub type Result<T> = std::result::Result<T, Error>;
