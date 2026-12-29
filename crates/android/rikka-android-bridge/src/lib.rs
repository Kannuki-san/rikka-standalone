//! Lets apps for Android use libraries for ARM64 on this machine.
//!
//! Android's runtime hands such libraries to a native bridge. This one keeps
//! Android's own dynamic linker and C library for ARM64 beside those of the
//! machine in the process of the app, and translates their instructions. All
//! other libraries of Android are those of the machine: for ARM64 there are
//! stand-ins, whose functions halt and are answered by the real ones.

mod bridge;
mod calls;
mod crash;
mod error;
mod files;
mod foreign;
mod jni;
mod loader;
mod memory;
mod numbers;
mod pages;
mod signals;
mod syscalls;
mod thread;

pub use bridge::{LIBRARY, library, serve, without_call_checks};
pub use error::{Error, Result};
pub use foreign::{FOLDER, File, files};
