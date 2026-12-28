/// Why a property cannot be stored.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("property has no valid name")]
    Name,
    #[error("property {0} is read-only and already set")]
    ReadOnly(String),
    #[error("value of property {0} is too long")]
    Value(String),
    #[error("property area is full")]
    Full,
    #[error("failed to map property area")]
    Map(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
