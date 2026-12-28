//! Reads and lays out the ELF images of Android programs, and writes shared
//! libraries whose functions are answered by the host.

mod error;
mod image;
mod library;

pub use error::{Error, Result};
pub use image::{Image, Segment, Symbols};
pub use library::{Library, Word};
