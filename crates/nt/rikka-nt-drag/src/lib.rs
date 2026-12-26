//! Drag and drop of Windows programs over that of the desktop.
//!
//! What a program drags leaves its windows as a drag of the desktop, and what
//! comes over them is told to the object the program registered for it, or to
//! the window itself where that only knows files.

mod data;
mod format;
mod library;
mod memory;
mod picture;
mod source;
mod target;

pub use library::{drag_library, drag_receiver};
