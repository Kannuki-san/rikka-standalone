//! Plays a video project in a window: the clock, the frames drawn ahead of it, and the sound
//! that keeps in step with it.

mod clock;
mod playback;
mod preview;
mod readout;
mod transport;
mod voices;

pub use playback::Playback;
pub use preview::Preview;
pub use readout::Readout;
pub use transport::{Direction, Transport};
