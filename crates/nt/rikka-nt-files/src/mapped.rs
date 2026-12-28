use std::fs::File;
use std::io;
use std::os::fd::AsFd;

use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

const PAGE_LEN: u64 = 0x1000;

/// Contents of a file that are read from the disk as they are looked at. The
/// file must not get shorter while this is there.
#[derive(Debug)]
pub struct MappedFile {
    start: *const u8,
    mapped_len: usize,
    skipped: usize,
}

unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}

impl MappedFile {
    /// All of a file.
    pub fn new(file: &File) -> io::Result<Self> {
        Self::part(file, 0, file.metadata()?.len() as usize)
    }

    /// `len` bytes of a file from `offset` on.
    pub fn part(file: impl AsFd, offset: u64, len: usize) -> io::Result<Self> {
        let skipped = (offset % PAGE_LEN) as usize;
        if len == 0 {
            return Ok(Self {
                start: std::ptr::dangling(),
                mapped_len: 0,
                skipped: 0,
            });
        }
        let mapped_len = skipped + len;
        let start = unsafe {
            mmap(
                std::ptr::null_mut(),
                mapped_len,
                ProtFlags::READ,
                MapFlags::PRIVATE,
                file,
                offset - skipped as u64,
            )
        }?;
        Ok(Self {
            start: start.cast(),
            mapped_len,
            skipped,
        })
    }
}

impl AsRef<[u8]> for MappedFile {
    fn as_ref(&self) -> &[u8] {
        let whole = unsafe { std::slice::from_raw_parts(self.start, self.mapped_len) };
        &whole[self.skipped..]
    }
}

impl Drop for MappedFile {
    fn drop(&mut self) {
        if self.mapped_len > 0 {
            let _ = unsafe { munmap(self.start.cast_mut().cast(), self.mapped_len) };
        }
    }
}
