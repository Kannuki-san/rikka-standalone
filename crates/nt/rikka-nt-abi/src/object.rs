use crate::NtStatus;

/// A reference to a kernel object, or one of the pseudo handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Handle(pub u64);

impl Handle {
    pub const NULL: Self = Self(0);
    pub const CURRENT_PROCESS: Self = Self(-1i64 as u64);
    pub const CURRENT_THREAD: Self = Self(-2i64 as u64);
    pub const CURRENT_PROCESS_TOKEN: Self = Self(-4i64 as u64);
    pub const CURRENT_THREAD_TOKEN: Self = Self(-5i64 as u64);
    pub const CURRENT_EFFECTIVE_TOKEN: Self = Self(-6i64 as u64);

    pub fn is_null(self) -> bool {
        self.0 == 0
    }

    /// Whether this stands for something of the caller, and so is never closed.
    pub fn is_pseudo(self) -> bool {
        (Self::CURRENT_EFFECTIVE_TOKEN.0..=Self::CURRENT_PROCESS.0).contains(&self.0)
    }
}

/// `UNICODE_STRING`: a counted UTF-16 string, its lengths in bytes.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct UnicodeString {
    pub length: u16,
    pub maximum_length: u16,
    pub padding: u32,
    pub buffer: u64,
}

/// `OBJECT_ATTRIBUTES`: which object a call means.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ObjectAttributes {
    pub length: u32,
    pub padding: u32,
    pub root_directory: Handle,
    pub object_name: u64,
    pub attributes: u32,
    pub attributes_padding: u32,
    pub security_descriptor: u64,
    pub security_quality_of_service: u64,
}

impl ObjectAttributes {
    pub const INHERIT: u32 = 0x0000_0002;
    pub const PERMANENT: u32 = 0x0000_0010;
    pub const CASE_INSENSITIVE: u32 = 0x0000_0040;
    pub const OPEN_IF: u32 = 0x0000_0080;
}

/// `IO_STATUS_BLOCK`: how an operation on a file ended.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct IoStatusBlock {
    pub status: NtStatus,
    pub padding: u32,
    pub information: u64,
}

/// `CLIENT_ID`: a thread and the process it runs in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct ClientId {
    pub process: u64,
    pub thread: u64,
}
