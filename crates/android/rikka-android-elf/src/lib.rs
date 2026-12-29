//! Reads and lays out the ELF images of Android programs, and writes programs
//! and shared libraries whose functions are answered by the host.

mod error;
mod exports;
mod image;
mod library;

pub use error::{Error, Result};
pub use exports::{Export, ExportKind, Interface, interface};
pub use image::{Image, Machine, Segment, Symbols};
pub use library::{Door, Library, Word};
