/// Why a description of a keyboard cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("key character map is broken in line {line}: {text}")]
    CharacterMap { line: usize, text: String },
    #[error("keymap is broken")]
    Keymap,
}

pub type Result<T> = std::result::Result<T, Error>;
