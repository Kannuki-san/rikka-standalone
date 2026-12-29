//! Keys as Android knows them: their numbers, and the characters they type.

mod character_map;
mod error;
mod keys;
mod layout;

pub use character_map::{KeyCharacterMap, Modifiers};
pub use error::{Error, Result};
pub use keys::key_code;
pub use layout::{Layout, Meaning};
