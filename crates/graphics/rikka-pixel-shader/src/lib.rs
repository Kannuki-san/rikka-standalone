//! Small Slang programs that paint pictures and materials.
//!
//! A program is one function: `float4 paint(Pixel p)` for a picture, or
//! `Surface surface(Pixel p)` for a material whose maps all come from the same code. It may
//! call everything in `library.slang`. It is checked before it is compiled, since a program
//! that never ends would take the GPU away from the whole desktop.

mod check;
mod compile;
mod error;
mod turns;
mod words;

pub use compile::{Map, PixelShader, compile, compile_cover};
pub use error::{Error, Result};

/// The functions a program may call, as Slang source with a comment on each.
pub const LIBRARY: &str = include_str!("../shaders/library.slang");
