use std::os::fd::OwnedFd;

/// Where a part of an image lies in its memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plane {
    pub offset: u32,
    pub stride: u32,
}

/// An image in memory that processes and devices share.
#[derive(Debug)]
pub struct Dmabuf {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub file: OwnedFd,
    pub planes: Vec<Plane>,
    /// Whether devices reach the memory without looking into the caches of the
    /// processor.
    pub is_uncached_by_devices: bool,
}
