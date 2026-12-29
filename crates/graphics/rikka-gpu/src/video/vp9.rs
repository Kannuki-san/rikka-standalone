use std::ffi::{CStr, c_void};
use std::ptr;

use ash::vk;

pub(crate) const EXTENSION: &CStr = c"VK_KHR_video_decode_vp9";

pub const DECODE_VP9: vk::VideoCodecOperationFlagsKHR =
    vk::VideoCodecOperationFlagsKHR::from_raw(1 << 3);

#[repr(C)]
#[derive(Debug)]
pub(crate) struct DecodeVp9Features {
    kind: vk::StructureType,
    next: *mut c_void,
    decodes: vk::Bool32,
}

#[repr(C)]
#[derive(Debug)]
pub struct DecodeVp9Profile {
    kind: vk::StructureType,
    next: *const c_void,
    profile: u32,
}

#[repr(C)]
#[derive(Debug)]
pub struct DecodeVp9Limits {
    kind: vk::StructureType,
    next: *mut c_void,
    highest_level: u32,
}

unsafe impl vk::ExtendsDeviceCreateInfo for DecodeVp9Features {}

impl DecodeVp9Features {
    pub(crate) fn enabled() -> Self {
        Self {
            kind: vk::StructureType::from_raw(1_000_514_000),
            next: ptr::null_mut(),
            decodes: vk::TRUE,
        }
    }
}

impl DecodeVp9Profile {
    #[must_use]
    pub fn new(profile: u32) -> Self {
        Self {
            kind: vk::StructureType::from_raw(1_000_514_003),
            next: ptr::null(),
            profile,
        }
    }
}

impl Default for DecodeVp9Limits {
    fn default() -> Self {
        Self {
            kind: vk::StructureType::from_raw(1_000_514_001),
            next: ptr::null_mut(),
            highest_level: 0,
        }
    }
}
