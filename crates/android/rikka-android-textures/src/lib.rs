//! Textures in the compressed formats of phones, for graphics processors that
//! do not know them: a compute shader lays them out plainly while they are
//! copied into an image.

mod decoder;
mod format;
mod kernels;
mod regions;

pub use decoder::{Copy, Decoder, Support};
pub use format::Compressed;
