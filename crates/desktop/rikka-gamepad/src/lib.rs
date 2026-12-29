//! The gamepads of this machine.

mod evdev;
mod gamepads;
mod pad;

pub use gamepads::{Event, Gamepads, Identity, Rumble};
pub use pad::{Button, Pad};
