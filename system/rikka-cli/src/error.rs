use std::io;

use rikka_seam::SeamError;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("no Rikka session found ({0})")]
    NoSession(String),

    #[error("{0}")]
    NoProvider(io::Error),

    #[error("session ended")]
    SessionEnded,

    #[error("cannot spawn watcher thread: {0}")]
    WatchThread(io::Error),

    #[error("invalid JSON: {0}")]
    InvalidJson(SeamError),

    #[error("no wallpaper `{0}`")]
    NoSuchWallpaper(String),

    #[error(transparent)]
    Seam(#[from] SeamError),

    #[error(transparent)]
    Settings(#[from] rikka_settings::Error),

    #[error("no software `{0}`")]
    NoSuchSoftware(String),

    #[error("no component `{0}`")]
    NoSuchComponent(String),

    #[error("unknown program")]
    UnknownProgram,

    #[error("program ended with {0}")]
    ProgramFailed(i32),

    #[error("cannot run rikka-nt: {0}")]
    Runtime(io::Error),

    #[error(transparent)]
    Launch(#[from] rikka_nt_launch::Error),

    #[error(transparent)]
    WindowsHome(#[from] rikka_nt_home::Error),

    #[error(transparent)]
    Open(#[from] rikka_open::Error),

    #[error(transparent)]
    Android(#[from] rikka_android_session::Error),

    #[error("google has given this device no ID yet: open the play store once and try again")]
    NoGoogleDevice,

    #[error(transparent)]
    AndroidHome(#[from] rikka_android_home::Error),

    #[error(transparent)]
    Folders(#[from] rikka_dirs::Error),

    #[error("cannot install Windows: {0}")]
    Provision(rikka_nt_provision::Failure),

    #[error("cannot write output")]
    Output(#[from] io::Error),

    #[error("cannot write JSON")]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub(crate) fn is_closed_output(&self) -> bool {
        match self {
            Self::Output(error) => error.kind() == io::ErrorKind::BrokenPipe,
            Self::Json(error) => error.io_error_kind() == Some(io::ErrorKind::BrokenPipe),
            _ => false,
        }
    }
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;
