//! Constants and structures of the virtual memory calls.

use crate::Handle;

pub const PAGE_SIZE: usize = 0x1000;
pub const ALLOCATION_GRANULARITY: usize = 0x1_0000;
pub const LOWEST_USER_ADDRESS: usize = 0x1_0000;
pub const HIGHEST_USER_ADDRESS: usize = 0x7fff_fffe_ffff;

pub const PAGE_NOACCESS: u32 = 0x01;
pub const PAGE_READONLY: u32 = 0x02;
pub const PAGE_READWRITE: u32 = 0x04;
pub const PAGE_WRITECOPY: u32 = 0x08;
pub const PAGE_EXECUTE: u32 = 0x10;
pub const PAGE_EXECUTE_READ: u32 = 0x20;
pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
pub const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
pub const PAGE_GUARD: u32 = 0x100;
pub const PAGE_NOCACHE: u32 = 0x200;
pub const PAGE_WRITECOMBINE: u32 = 0x400;
/// All that says how to treat pages and changes nothing about what they allow.
pub const PAGE_TREATMENT: u32 = 0xf000_0000;

pub const MEM_COMMIT: u32 = 0x0000_1000;
pub const MEM_RESERVE: u32 = 0x0000_2000;
pub const MEM_DECOMMIT: u32 = 0x0000_4000;
pub const MEM_REPLACE_PLACEHOLDER: u32 = 0x0000_4000;
pub const MEM_RESERVE_PLACEHOLDER: u32 = 0x0004_0000;
pub const MEM_COALESCE_PLACEHOLDERS: u32 = 0x0000_0001;
pub const MEM_PRESERVE_PLACEHOLDER: u32 = 0x0000_0002;
pub const MEM_RELEASE: u32 = 0x0000_8000;
pub const MEM_FREE: u32 = 0x0001_0000;
pub const MEM_PRIVATE: u32 = 0x0002_0000;
pub const MEM_MAPPED: u32 = 0x0004_0000;
pub const MEM_RESET: u32 = 0x0008_0000;
pub const MEM_TOP_DOWN: u32 = 0x0010_0000;
pub const MEM_WRITE_WATCH: u32 = 0x0020_0000;
pub const MEM_RESET_UNDO: u32 = 0x0100_0000;
pub const MEM_LARGE_PAGES: u32 = 0x2000_0000;
pub const MEM_IMAGE: u32 = 0x0100_0000;

/// `MEMORY_BASIC_INFORMATION`: a run of pages that share their attributes.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct BasicInformation {
    pub base_address: u64,
    pub allocation_base: u64,
    pub allocation_protect: u32,
    pub partition: u32,
    pub region_size: u64,
    pub state: u32,
    pub protect: u32,
    pub kind: u32,
    pub padding: u32,
}

/// `MEMORY_IMAGE_INFORMATION`: the image an address belongs to.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ImageInformation {
    pub image_base: u64,
    pub size_of_image: u64,
    pub flags: u32,
    pub padding: u32,
}

/// Whose memory a call works on.
pub fn is_current_process(handle: Handle) -> bool {
    handle == Handle::CURRENT_PROCESS
}
