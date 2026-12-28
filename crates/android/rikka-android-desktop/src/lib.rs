//! The windows of Android's tasks on a Wayland desktop. Every layer an app
//! draws reaches the compositor as it is, in memory of the graphics processor
//! and with the fences that go with it.

mod allocator;
mod buffer;
mod desktop;
mod error;
mod feedback;
mod fit;
mod input;
mod plain;
mod scene;
mod seat;
mod window;

pub use allocator::{Allocator, Usage};
pub use buffer::{Dmabuf, Plane};
pub use desktop::{Desktop, Screen};
pub use error::{Error, Result};
pub use input::{Input, Scroll};
pub use scene::{Contents, Piece, Released, Transform};

/// Something that happens to a window.
#[derive(Debug)]
pub enum Event {
    /// The compositor shows this many pixels where programs count one.
    Scaled(f64),
    /// The compositor gave a window its size in pixels.
    Resized {
        window: i32,
        width: i32,
        height: i32,
    },
    /// The person wants a window closed.
    Closed {
        window: i32,
    },
    /// The keyboard goes to a window, or away from it.
    Focused {
        window: i32,
        is_focused: bool,
    },
    /// A window may draw again: the time its last frame showed, and how long
    /// each takes, in nanoseconds.
    Frame {
        window: i32,
    },
    /// The compositor has given buffers back.
    Released,
    Input {
        window: i32,
        input: Input,
    },
    /// The input method shows text it is not sure of, with the cursor at a byte
    /// of it.
    Composing {
        window: i32,
        text: String,
        cursor: usize,
    },
    /// The input method wrote text.
    Written {
        window: i32,
        text: String,
    },
    /// What the keys type, as a keymap of xkb.
    Keymap(String),
}
