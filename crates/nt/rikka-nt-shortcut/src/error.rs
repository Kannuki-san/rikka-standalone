#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("not a shortcut")]
    Foreign,
    #[error("the shortcut is truncated")]
    Truncated,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
