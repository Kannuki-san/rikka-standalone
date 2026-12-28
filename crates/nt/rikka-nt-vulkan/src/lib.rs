//! `vulkan-1.dll` for Windows programs: the Vulkan of the host with windows of
//! Windows to show pictures in and handles of Windows to share things by.

mod chain;
mod device;
mod fence_time;
mod fences;
mod guests;
mod host;
mod instance;
mod latency;
mod memory;
mod modern;
mod names;
mod narrow;
mod sharing;
mod signals;
mod submit;
mod surface;
mod swapchain;

pub use host::vulkan_library;
