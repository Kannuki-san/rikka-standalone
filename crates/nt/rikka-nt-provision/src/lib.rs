//! Gets Windows for a machine: from the service that keeps one for all people of
//! it, or into the person's own folder where there is no such service.

mod failure;
mod provision;
#[doc(hidden)]
pub mod service;
mod step;

pub use failure::Failure;
pub use provision::Provision;
pub use rikka_nt_setup::Phase;
pub use step::{Progress, Step};

/// How much gets downloaded, about.
pub const DOWNLOAD_BYTES: u64 = 2_650_000_000;
/// How much room it takes, about.
pub const DISK_BYTES: u64 = 6_650_000_000;
