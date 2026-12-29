use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

use rikka_android_gralloc::write_back;
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

const DEVICE: &str = "/dev/udmabuf";
const NAME: &str = "rikka-android-buffer";
const CREATE: libc::Ioctl = 0x4018_7542_u32 as libc::Ioctl;
const CLOSE_ON_EXEC: u32 = 1;
const LARGEST_PAGE: u64 = 1 << 16;

#[repr(C)]
struct Create {
    memory: u32,
    flags: u32,
    offset: u64,
    len: u64,
}

/// Writes the zeros of new memory out of the caches, which would otherwise
/// overwrite later what a device has drawn.
fn settle(memory: &OwnedFd, len: usize) -> io::Result<()> {
    unsafe {
        let start = mmap(
            std::ptr::null_mut(),
            len,
            ProtFlags::READ,
            MapFlags::SHARED | MapFlags::POPULATE,
            memory,
            0,
        )?;
        write_back(std::slice::from_raw_parts(start.cast(), len));
        munmap(start, len)?;
    }
    Ok(())
}

pub(crate) fn plain_memory(len: u64, is_uncached_by_devices: bool) -> io::Result<OwnedFd> {
    let len = len.next_multiple_of(LARGEST_PAGE);
    let memory = memfd_create(NAME, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
    ftruncate(&memory, len)?;
    fcntl_add_seals(&memory, SealFlags::SHRINK)?;
    let device = match File::options().read(true).write(true).open(DEVICE) {
        Ok(device) => device,
        Err(error) => {
            tracing::debug!(%error, "buffers stay with the processor");
            return Ok(memory);
        }
    };
    let create = Create {
        memory: memory.as_raw_fd() as u32,
        flags: CLOSE_ON_EXEC,
        offset: 0,
        len,
    };
    let shared = match unsafe { libc::ioctl(device.as_raw_fd(), CREATE, &create) } {
        -1 => return Err(io::Error::last_os_error()),
        shared => unsafe { OwnedFd::from_raw_fd(shared) },
    };
    if is_uncached_by_devices {
        settle(&memory, len as usize)?;
    }
    Ok(shared)
}
