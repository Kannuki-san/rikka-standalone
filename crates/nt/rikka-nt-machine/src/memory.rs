use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::{self, NonNull};

use rikka_nt_ring0_abi::{Order, PAGE_LEN};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

use crate::{Error, Result};

const FIRST_FREE: u64 = 0x10_0000;

/// The memory of a machine, which only takes what is written to.
#[derive(Debug)]
pub struct Memory {
    file: OwnedFd,
    start: NonNull<u8>,
    len: u64,
    next: u64,
}

unsafe impl Send for Memory {}
unsafe impl Sync for Memory {}

impl Memory {
    /// # Errors
    ///
    /// Fails when Linux gives no address space.
    pub fn new(len: u64) -> Result<Self> {
        let len = len.next_multiple_of(PAGE_LEN);
        let file = memfd_create("rikka-nt-machine", MemfdFlags::CLOEXEC)?;
        ftruncate(&file, len)?;
        let start = unsafe {
            mmap(
                ptr::null_mut(),
                len as usize,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED | MapFlags::NORESERVE,
                &file,
                0,
            )?
        };
        Ok(Self {
            file,
            start: NonNull::new(start.cast()).ok_or(Error::MemoryFull)?,
            len,
            next: FIRST_FREE,
        })
    }

    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn host_address(&self) -> u64 {
        self.start.as_ptr() as u64
    }

    pub(crate) fn free_from(&self) -> u64 {
        self.next
    }

    /// Takes whole pages, which are empty, and tells their physical address.
    ///
    /// # Errors
    ///
    /// Fails when not as much is left.
    pub fn take(&mut self, len: u64) -> Result<u64> {
        let at = self.next;
        let end = len
            .checked_next_multiple_of(PAGE_LEN)
            .and_then(|len| at.checked_add(len))
            .filter(|&end| end <= self.len)
            .ok_or(Error::MemoryFull)?;
        self.next = end;
        Ok(at)
    }

    /// Where bytes are in this process, or nothing when they are not all there.
    #[must_use]
    pub fn place(&self, at: u64, len: usize) -> Option<*mut u8> {
        let end = at.checked_add(len as u64)?;
        (end <= self.len).then(|| unsafe { self.start.as_ptr().add(at as usize) })
    }

    /// Copies bytes out, or tells that they are not all there.
    #[must_use]
    pub fn read(&self, at: u64, len: usize) -> Option<Vec<u8>> {
        let from = self.place(at, len)?;
        let mut bytes = Vec::with_capacity(len);
        unsafe {
            ptr::copy_nonoverlapping(from, bytes.as_mut_ptr(), len);
            bytes.set_len(len);
        }
        Some(bytes)
    }

    /// Copies bytes in.
    ///
    /// # Errors
    ///
    /// Fails when they do not fit.
    pub fn write(&self, at: u64, bytes: &[u8]) -> Result<()> {
        let to = self.place(at, bytes.len()).ok_or(Error::MemoryFull)?;
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len()) };
        Ok(())
    }

    pub(crate) fn order(&self, at: u64, number: usize) -> Result<*mut Order> {
        let at = at + (number * size_of::<Order>()) as u64;
        let place = self.place(at, size_of::<Order>());
        Ok(place.ok_or(Error::MemoryFull)?.cast())
    }

    pub(crate) fn read_word(&self, at: u64) -> Result<u64> {
        let from = self.place(at, 8).ok_or(Error::MemoryFull)?;
        Ok(unsafe { from.cast::<u64>().read_volatile() })
    }

    pub(crate) fn write_word(&self, at: u64, value: u64) -> Result<()> {
        let to = self.place(at, 8).ok_or(Error::MemoryFull)?;
        unsafe { to.cast::<u64>().write_volatile(value) };
        Ok(())
    }
}

impl AsFd for Memory {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        let unmapped = unsafe { munmap(self.start.as_ptr().cast(), self.len as usize) };
        if let Err(error) = unmapped {
            tracing::error!(%error, "failed to unmap memory of the machine");
        }
    }
}
