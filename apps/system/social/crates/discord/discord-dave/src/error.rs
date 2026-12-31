#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("end-to-end encryption failed: {0}")]
pub struct Error(String);

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn new(error: impl std::fmt::Display) -> Error {
        Error(error.to_string())
    }
}
