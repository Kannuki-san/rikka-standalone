//! Runs programs of Windows, keeps account of what runs, and shows programs to
//! the desktop as if they were its own.

mod acquaintances;
mod components;
mod entries;
mod error;
mod host;
mod invocation;
mod launcher;
mod logs;
mod processes;
mod runs;
mod shortcuts;
mod supervise;
mod target;

pub use components::{Category, Component};
pub use error::{Error, Result};
pub use host::{Card, GpuVendor, Host, Ntsync, Priorities};
pub use invocation::{Invocation, Tool};
pub use launcher::{Exit, Folders, Launcher, Preparation};

/// About how much is downloaded besides Windows for what most programs count
/// on.
pub const RUNTIMES_BYTES: u64 = 430_000_000;
/// About how much room that takes.
pub const RUNTIMES_DISK_BYTES: u64 = 1_500_000_000;
pub use logs::logs;
pub use processes::WindowsProcess;
pub use runs::{Purpose, RunRecord, Runs};
