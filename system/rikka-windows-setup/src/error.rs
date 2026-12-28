#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}")]
    Usage(&'static str),
    #[error("failed to install Windows: {0}")]
    Install(rikka_nt_provision::Failure),
    #[error("failed to serve on the system bus: {0}")]
    Serve(#[source] zbus::Error),
    #[error("failed to tell of progress: {0}")]
    Tell(#[source] zbus::Error),
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;
