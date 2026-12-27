//! What user mode and the subsystem server tell each other.

use crate::Plain;

/// `PORT_VIEW`: memory a client shares with the server it connects to.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct PortView {
    pub length: u32,
    pub padding: u32,
    pub section: u64,
    pub section_offset: u32,
    pub offset_padding: u32,
    pub view_size: u64,
    pub view_base: u64,
    pub remote_base: u64,
}

/// `REMOTE_PORT_VIEW`: memory the server shares in return.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct RemotePortView {
    pub length: u32,
    pub padding: u32,
    pub view_size: u64,
    pub view_base: u64,
}

/// `CSR_API_CONNECTINFO`: where the server keeps its read-only data.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ConnectionInformation {
    pub shared_base: u64,
    pub static_data: u64,
    pub server_process: u64,
    pub reserved: u64,
    pub server_index: u32,
    pub status: u32,
    pub data: u64,
}

/// The part of `CSR_API_MSG` before the arguments of a call.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct MessageHeader {
    pub data_length: u16,
    pub total_length: u16,
    pub kind: u16,
    pub data_offset: u16,
    pub client: crate::ClientId,
    pub message_id: u32,
    pub padding: u32,
    pub callback_id: u64,
    pub capture: u64,
    pub number: u32,
    pub result: u32,
}

/// `BASE_STATIC_SERVER_DATA`, by the offsets of its fields.
pub mod base_data {
    pub const LEN: usize = 0xa00;
    pub const WINDOWS_DIRECTORY: usize = 0x00;
    pub const SYSTEM_DIRECTORY: usize = 0x10;
    pub const NAMED_OBJECTS: usize = 0x20;
    pub const MAJOR_VERSION: usize = 0x30;
    pub const MINOR_VERSION: usize = 0x32;
    pub const BUILD: usize = 0x34;
    pub const BOOT_TIME: usize = 0x140;
    pub const CURRENT_TIME: usize = 0x148;
    /// Which parts of `.ini` files lie in the registry instead.
    pub const FILE_MAPPING: usize = 0x170;
    pub const FILE_MAPPING_LEN: usize = 0x20;
    pub const TIME_ZONE: usize = 0x9c8;
    pub const APP_CONTAINER_OBJECTS: usize = 0x9d8;
    pub const SELF: usize = 0x9e8;
    pub const USER_OBJECTS: usize = 0x9f0;
}

const _: () = {
    assert!(size_of::<PortView>() == 0x30);
    assert!(size_of::<RemotePortView>() == 0x18);
    assert!(size_of::<ConnectionInformation>() == 0x30);
    assert!(core::mem::offset_of!(MessageHeader, capture) == 0x28);
    assert!(size_of::<MessageHeader>() == 0x38);
};

unsafe impl Plain for PortView {}
unsafe impl Plain for RemotePortView {}
unsafe impl Plain for ConnectionInformation {}
unsafe impl Plain for MessageHeader {}
