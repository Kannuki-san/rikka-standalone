//! Devices that speak HID, as Windows describes them, and the gamepads of this
//! machine.

mod descriptor;
mod evdev;
mod gamepads;
mod pad;
mod preparsed;

pub use descriptor::{Descriptor, Kind, Report};
pub use gamepads::{Event, Gamepads, Identity, Rumble};
pub use pad::{Button, Pad, REPORT_DESCRIPTOR, REPORT_LEN};
