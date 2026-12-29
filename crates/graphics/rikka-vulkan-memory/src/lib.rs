//! Gives buffers and images places in blocks of device memory.
//!
//! An [`Allocator`] takes few large blocks from the driver and hands out
//! ranges of them. What wants memory of its own names its [`Owner`]. Memory
//! the processor can see stays mapped for as long as it exists.

mod allocator;
mod ranges;

pub use allocator::{Allocation, Allocator, BlockSizes, Owner, Placement, Request, Tiling, Usage};
pub use ranges::{Range, Ranges};

use rikka_vulkan::vk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the memory is full")]
    Full,
    #[error("no memory of the device serves the purpose")]
    Unsuitable,
    #[error("the driver refused memory: {0}")]
    Driver(vk::Result),
}

impl From<vk::Result> for Error {
    fn from(result: vk::Result) -> Self {
        match result {
            vk::Result::ERROR_OUT_OF_DEVICE_MEMORY | vk::Result::ERROR_OUT_OF_HOST_MEMORY => {
                Self::Full
            }
            result => Self::Driver(result),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
