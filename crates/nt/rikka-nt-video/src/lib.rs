//! What the video functions of Direct3D mean in terms of Vulkan and of plain
//! numbers: pictures to decode as DXVA describes them, colour spaces, and where
//! a processor puts what it is given.

pub mod av1;
mod bits;
mod bitstream;
pub mod h264;
pub mod hevc;
mod picture;
mod placement;
mod raw;
mod space;
pub mod vp9;

pub use bitstream::{Bitstream, Slicing};
pub use picture::{Info, Known, Parameters, Picture, Profile, Reference, Request};
pub use placement::{Placement, Turn};
pub use space::{
    Conversion, Depth, Light, Matrix, Primaries, Range, Signal, Space, Transfer, Tuning,
};
