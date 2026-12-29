//! Tells which files a shell command changed, by comparing the working trees it could reach
//! before and after it.
//!
//! [`Tracking`] follows one command. Commands and ADE's own writes that overlap share what
//! happened in between: every change goes to one of them, once.

mod change_set;
mod command;
mod segment;
mod tracking;
mod tree;
mod trees;

pub use change_set::{ChangeSet, Unlisted};
pub use tracking::{Standing, Tracking};
pub use trees::{apart_from_all_commands, apart_from_commands};
