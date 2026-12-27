//! What the graphics driver made of a program's shaders, kept between its runs.
//!
//! Each program has two files in a folder of the driver that made them: the
//! compressed binaries one behind the other, and an index with one record for
//! each. The first process of a program writes, others only read. A record is
//! written behind its binary, so what a crash leaves unfinished is never found,
//! and a checksum tells a damaged binary.
//!
//! A third file beside the folders of the drivers names the shaders the program
//! drew with, so that a new driver compiles those before all others. It has a
//! writer of its own, for processes on different drivers share it.

mod append;
mod cache;
mod index;
mod key;
mod part;
mod unused;
mod used;

pub use cache::ShaderCache;
pub use key::ShaderKey;
pub use part::{BinaryPart, DictionaryError, without_dictionary};

/// Why a cache could not be opened.
#[derive(Debug, thiserror::Error)]
#[error("failed to open shader cache: {0}")]
pub struct Error(#[from] std::io::Error);
