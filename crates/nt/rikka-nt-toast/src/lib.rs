//! The notifications of modern Windows programs as those of the desktop.
//!
//! Programs describe a notification in XML and hand it to a manager. The one
//! of Windows needs services of its shell; this one needs only the desktop.

mod arguments;
mod contents;
mod delivery;
mod history;
mod inspect;
mod library;
mod manager;
mod notifier;
mod toast;

pub use contents::{Action, Contents};
pub use library::{toast_library, toast_values};
