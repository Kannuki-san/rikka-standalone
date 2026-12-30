use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{}: {source}", path.display())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{}: {source}", path.display())]
    Toml {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("the benchmarks workspace does not hold {}", .0.display())]
    Outside(PathBuf),
    #[error("no engine is called {0}")]
    UnknownEngine(String),
    #[error("found no version of {0}")]
    UnknownVersion(&'static str),
    #[error("git {0} failed")]
    Git(&'static str),
    #[error("only a whole suite can be recorded; leave out the names of cases")]
    PartialRecord,
    #[error("{0}")]
    Measuring(String),
    #[error("no page shows the suite {0}")]
    UnknownSuite(String),
    #[error("the page of {suite} does not show {case}, which was measured")]
    Unpublished { suite: String, case: String },
    #[error("the page of {suite} shows {case}, which was not measured")]
    Unmeasured {
        suite: &'static str,
        case: &'static str,
    },
}

impl Error {
    pub(crate) fn file(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::File { path, source }
    }
}
