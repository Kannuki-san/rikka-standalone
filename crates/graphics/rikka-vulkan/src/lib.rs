//! Vulkan 1.4 and the extensions Rikka draws with, written from the registry
//! of Khronos when this crate is built.
//!
//! [`Entry`] opens the loader, [`Instance`] and [`Device`] hold every command
//! of their level in one table, whichever version or extension it comes from.
//! Names promoted into Vulkan are only here under their current name, and what
//! newer commands have replaced is out of sight in [`Replaced`]. Structures are
//! built with methods that borrow what they point at, [`vk::Extends`] says
//! which of them may be chained to which.
//!
//! Commands are `unsafe`: the rules of the specification are the caller's to
//! keep. Host allocation callbacks are never passed on.

mod commands;
mod device;
mod entry;
mod instance;
mod listing;
mod replaced;
pub mod vk;

pub use commands::{DeviceCommands, EntryCommands, InstanceCommands, ReplacedCommands};
pub use device::Device;
pub use entry::{Entry, LoadError};
pub use instance::Instance;
pub use replaced::Replaced;

/// What a command answers: its results, or why there are none.
pub type Result<T, E = vk::Result> = std::result::Result<T, E>;
