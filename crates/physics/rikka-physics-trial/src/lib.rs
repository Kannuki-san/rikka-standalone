//! Tries out how a figure swings: it walks, jumps and turns or plays its own animation, someone
//! pulls its hair, and the wind blows. Works for whatever a [`BoneRig`] can be made from, and
//! needs neither a window nor a GPU.
//!
//! [`BoneRig`]: rikka_physics_bones::BoneRig

mod act;
mod guides;
mod trial;

pub use act::{Act, Arms};
pub use guides::{Aids, Guides};
pub use rikka_physics_bones::{Error, Pull, Result, RigSource};
pub use rikka_physics_tailor::Wind;
pub use trial::{Hands, Reached, Trial};
