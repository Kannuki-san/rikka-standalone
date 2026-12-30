#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is a repository, but not one for Nix: it has no flake.nix")]
    NotAFlake(String),

    #[error("cannot find {0}")]
    NotFound(String),

    #[error("{0} is not a binary cache")]
    NoCache(String),

    #[error("{0} does not say which key signs it; paste its public key too")]
    NoKey(String),

    #[error("{0} offers nothing for this computer")]
    Empty(String),

    #[error("cannot reach the server: {0}")]
    Network(#[source] rikka_net::Error),

    #[error("unexpected answer from nix: {0}")]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Search(nixpkgs_search::Error),

    #[error(transparent)]
    Nix(#[from] rikka_nix::Error),

    #[error(transparent)]
    Stored(#[from] rikka_file_format::Error),

    #[error("cancelled")]
    Cancelled,
}

impl Error {
    /// The reason alone, for a sentence that already says what failed.
    #[must_use]
    pub fn reason(&self) -> String {
        match self {
            Self::Search(nixpkgs_search::Error::Failed(reason)) => reason.clone(),
            error => error.to_string(),
        }
    }
}

impl From<rikka_net::Error> for Error {
    fn from(error: rikka_net::Error) -> Self {
        match error.is_cancelled() {
            true => Self::Cancelled,
            false => Self::Network(error),
        }
    }
}

impl From<nixpkgs_search::Error> for Error {
    fn from(error: nixpkgs_search::Error) -> Self {
        match error {
            nixpkgs_search::Error::Cancelled => Self::Cancelled,
            error => Self::Search(error),
        }
    }
}

impl From<nixpkgs_catalog::Error> for Error {
    fn from(error: nixpkgs_catalog::Error) -> Self {
        nixpkgs_search::Error::from(error).into()
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
