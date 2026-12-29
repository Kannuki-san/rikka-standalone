/// Why bytes are no image of a program for this machine.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("file is not a 64-bit little-endian elf image")]
    Format,
    #[error("image is made for machine {0}")]
    Machine(u16),
    #[error("image ends early")]
    Truncated,
    #[error("image has invalid segments")]
    Segments,
    #[error("library refers to unknown symbol {0}")]
    Symbol(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
