//! Devices that speak HID, as Windows describes them.

mod descriptor;
mod pad;
mod preparsed;

pub use descriptor::{Descriptor, Kind, Report};
pub use pad::{REPORT_DESCRIPTOR, REPORT_LEN, report};
