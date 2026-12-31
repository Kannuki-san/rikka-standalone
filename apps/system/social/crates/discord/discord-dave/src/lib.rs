//! Discord's end-to-end encryption of calls and streams (DAVE), without any input or output.
//!
//! [`Dave`] takes what the voice gateway says as [`Input`], answers with [`Reply`]s and seals and
//! opens media frames with the keys of the group.

mod code;
mod dave;
mod error;
mod messages;

pub use dave::{Dave, MAX_VERSION, SILENCE};
pub use error::{Error, Result};
pub use messages::{Input, Reply};
