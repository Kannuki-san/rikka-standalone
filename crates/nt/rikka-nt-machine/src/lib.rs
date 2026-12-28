//! The virtual machine drivers of Windows run in: its memory, its processors
//! and the kernel that runs on them in ring 0.
//!
//! Programs of the machine see that it is one: `cpuid` tells what KVM tells.

mod attached;
mod error;
mod exchange;
mod kernel;
mod machine;
mod memory;
mod orders;
mod paging;
mod processor;
mod program;

pub use error::{Error, Result};
pub use kernel::KernelImage;
pub use machine::{Ending, Host, Machine, Processor, Size, Start};
pub use memory::Memory;
pub use orders::Refusal;
pub use program::Segment;
