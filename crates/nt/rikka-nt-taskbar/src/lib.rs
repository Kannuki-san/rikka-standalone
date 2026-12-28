//! The taskbar as Windows programs know it: their icons become items in that
//! of the desktop, and their balloons become notifications.

mod balloons;
mod board;
mod icons;
mod order;
mod window;

pub use board::{Board, Told};
pub use order::{Balloon, Order, OrderKind, Severity};
pub use window::serve;
