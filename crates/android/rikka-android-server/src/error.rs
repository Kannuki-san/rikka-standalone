use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Clipboard(#[from] rikka_clipboard::Error),
    #[error(transparent)]
    Keyboard(#[from] rikka_android_keyboard::Error),
    #[error(transparent)]
    Binder(#[from] rikka_android_binder::Error),
    #[error(transparent)]
    Package(#[from] rikka_android_package::Error),
    #[error("failed to use a file")]
    Store(#[from] io::Error),
    #[error("stored state of android is broken")]
    State(#[from] serde_json::Error),
    #[error("{0} is not installed")]
    NotInstalled(String),
    #[error("{0} has nothing to open")]
    NothingToOpen(String),
    #[error("{0} is signed by somebody else than the installed version")]
    OtherSigner(String),
    #[error("{0} is neither from google nor from microg")]
    Forged(String),
    #[error("{name} is made for other processors: {processors}")]
    Processor { name: String, processors: String },
    #[error("failed to read the permissions of android")]
    Permissions(#[source] rikka_xml::Error),
    #[error("android does not tell its version")]
    Unversioned,
    #[error("{0} needs a newer android")]
    TooNew(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
