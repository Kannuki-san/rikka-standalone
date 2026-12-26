//! Windows images (`.wim` and `.esd`): what they hold, the contents of their
//! files, and cutting them into parts.

mod bits;
mod blob;
mod chunks;
mod description;
mod error;
mod fields;
mod header;
mod huffman;
mod lzms;
mod lzx;
mod matches;
mod split;
mod tree;
mod wim;
mod xpress;

pub use blob::Hash;
pub use description::{ImageDescription, WindowsDescription};
pub use error::{Error, Result};
pub use split::{Split, swm_name};
pub use tree::{File, Image, ReparsePoint};
pub use wim::{Blob, BlobReader, Wim};
