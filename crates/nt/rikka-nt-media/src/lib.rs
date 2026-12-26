//! Decoders for the media platform of Windows, whose own ones only run where
//! the software protection of Windows does. The library stands in for
//! `msmpeg2vdec.dll`, and its transforms decode with FFmpeg.

pub mod avc;
mod codec;
mod codec_api;
mod decoder;
mod graphics;
mod keys;
pub mod kinds;
mod library;
mod media;
pub mod picture;
pub mod registration;
mod result;
mod show;
pub mod sound;
mod stream;
mod transform;

pub use library::{media_library, media_values};
