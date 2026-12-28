use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, ftruncate, memfd_create};

const DEVICE: &str = "/dev/udmabuf";
const NAME: &str = "rikka-android-buffer";
/// `UDMABUF_CREATE` of the kernel.
const CREATE: libc::Ioctl = 0x4018_7542_u32 as libc::Ioctl;
const CLOSE_ON_EXEC: u32 = 1;
const PAGE: u64 = 4096;

/// `struct udmabuf_create` of the kernel.
#[repr(C)]
struct Create {
    memory: u32,
    flags: u32,
    offset: u64,
    len: u64,
}

/// Makes memory of the processor that graphics processors can use too, if the
/// machine lets the person do that.
pub(crate) fn plain_memory(len: u64) -> io::Result<OwnedFd> {
    let len = len.next_multiple_of(PAGE);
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
    match unsafe { libc::ioctl(device.as_raw_fd(), CREATE, &create) } {
        -1 => Err(io::Error::last_os_error()),
        shared => Ok(unsafe { OwnedFd::from_raw_fd(shared) }),
    }
}
