//! How event tracing lays out what it collects: buffers full of events, in
//! memory shared with those who read them as they come and in files that end
//! in `.etl`.

mod buffer;
mod enabled;
mod event;
mod file;

pub use buffer::{Buffer, BufferKind, HEADER_LEN};
pub use enabled::{Enabled, Wish};
pub use event::{CLASSIC_HEAD_LEN, Event, Extra, HEAD_LEN, Writer};
pub use file::FileHeader;
