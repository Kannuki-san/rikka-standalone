//! Timelines of the kernel's graphics devices, by which processes tell each
//! other when a picture is ready and when it is free again, and the fences
//! files carry.

mod implicit;
mod timelines;

pub use drm::control::syncobj::Handle;

pub use implicit::{readers_of, wait_signalled, written_by};
pub use timelines::RenderNode;
