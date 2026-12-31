//! Drag and drop between this program's Wayland surfaces and the rest of the session.
//!
//! A program keeps one [`Dragging`], implements [`DragHost`] for whatever owns its surfaces, starts
//! what its interface lifts with [`Dragging::begin`] and hands every [`DragEvent`] to
//! [`Dragging::handle_event`] on the thread that owns those surfaces.

mod data_device;
mod dragging;
mod ghost;
mod host;
mod wire;

pub use data_device::DragEvent;
pub use dragging::Dragging;
pub use host::{DragHost, Origin};
