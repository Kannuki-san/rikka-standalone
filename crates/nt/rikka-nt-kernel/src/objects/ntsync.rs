use std::ffi::c_ulong;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Descriptor;
use rustix::fs::{Mode, OFlags};

use super::sync::Deadline;
use crate::cpu::blocked;

const DEVICE: &str = "/dev/ntsync";
pub(super) const WAIT_LIMIT: usize = 64;
const REALTIME: u32 = 1;

const WRITE: c_ulong = 1;
const READ: c_ulong = 2;

const fn request<T>(direction: c_ulong, number: c_ulong) -> c_ulong {
    direction << 30 | (size_of::<T>() as c_ulong) << 16 | (b'N' as c_ulong) << 8 | number
}

pub(super) const CREATE_SEMAPHORE: c_ulong = request::<[u32; 2]>(WRITE, 0x80);
pub(super) const SEMAPHORE_RELEASE: c_ulong = request::<u32>(READ | WRITE, 0x81);
const WAIT_ANY: c_ulong = request::<WaitArguments>(READ | WRITE, 0x82);
const WAIT_ALL: c_ulong = request::<WaitArguments>(READ | WRITE, 0x83);
pub(super) const CREATE_MUTEX: c_ulong = request::<[u32; 2]>(WRITE, 0x84);
pub(super) const MUTEX_UNLOCK: c_ulong = request::<[u32; 2]>(READ | WRITE, 0x85);
pub(super) const MUTEX_KILL: c_ulong = request::<u32>(WRITE, 0x86);
pub(super) const CREATE_EVENT: c_ulong = request::<[u32; 2]>(WRITE, 0x87);
pub(super) const EVENT_SET: c_ulong = request::<u32>(READ, 0x88);
pub(super) const EVENT_RESET: c_ulong = request::<u32>(READ, 0x89);
pub(super) const EVENT_PULSE: c_ulong = request::<u32>(READ, 0x8a);
pub(super) const SEMAPHORE_READ: c_ulong = request::<[u32; 2]>(READ, 0x8b);
pub(super) const MUTEX_READ: c_ulong = request::<[u32; 2]>(READ, 0x8c);
pub(super) const EVENT_READ: c_ulong = request::<[u32; 2]>(READ, 0x8d);

#[derive(Debug, Default)]
#[repr(C)]
struct WaitArguments {
    timeout: u64,
    objects: u64,
    count: u32,
    index: u32,
    flags: u32,
    owner: u32,
    alert: u32,
    padding: u32,
}

pub(super) fn call<T>(file: &impl AsFd, request: c_ulong, argument: &mut T) -> io::Result<i32> {
    let file = file.as_fd().as_raw_fd();
    let result = unsafe { libc::ioctl(file, request, std::ptr::from_mut(argument)) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub(super) fn refused(error: io::Error) -> NtStatus {
    match error.raw_os_error() {
        Some(libc::EPERM) => NtStatus::MUTANT_NOT_OWNED,
        Some(libc::EOVERFLOW) => NtStatus::SEMAPHORE_LIMIT_EXCEEDED,
        Some(libc::EINVAL) => NtStatus::INVALID_PARAMETER,
        _ => NtStatus::INSUFFICIENT_RESOURCES,
    }
}

#[derive(Debug)]
pub(super) struct Device(OwnedFd);

impl Device {
    pub(super) fn open() -> io::Result<Self> {
        let device = rustix::fs::open(DEVICE, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?;
        Ok(Self(device))
    }

    pub(super) fn create(
        &self,
        request: c_ulong,
        mut arguments: [u32; 2],
    ) -> Result<OwnedFd, NtStatus> {
        let file = call(&self.0, request, &mut arguments).map_err(refused)?;
        Ok(unsafe { OwnedFd::from_raw_fd(file) })
    }

    pub(super) fn wait<'a>(
        &self,
        objects: impl Iterator<Item = &'a Descriptor>,
        wants_all: bool,
        deadline: Deadline,
        owner: u32,
        alert: Option<&Descriptor>,
    ) -> Result<Option<NtStatus>, NtStatus> {
        let mut files = [0u32; WAIT_LIMIT];
        let mut count = 0;
        for (file, object) in files.iter_mut().zip(objects) {
            *file = object.as_fd().as_raw_fd() as u32;
            count += 1;
        }
        let (timeout, flags) = match deadline {
            Deadline::Never => (u64::MAX, 0),
            Deadline::Monotonic(at) => (at, 0),
            Deadline::Realtime(at) => (at, REALTIME),
        };
        let mut arguments = WaitArguments {
            timeout,
            objects: files.as_ptr() as u64,
            count,
            flags,
            owner,
            alert: alert.map_or(0, |alert| alert.as_fd().as_raw_fd() as u32),
            ..WaitArguments::default()
        };
        let request = if wants_all { WAIT_ALL } else { WAIT_ANY };
        loop {
            match blocked(|| call(&self.0, request, &mut arguments)) {
                Ok(_) if arguments.index == count => return Ok(None),
                Ok(_) => return Ok(Some(NtStatus(arguments.index))),
                Err(error) => match error.raw_os_error() {
                    Some(libc::EINTR) => {}
                    Some(libc::ETIMEDOUT) => return Ok(Some(NtStatus::TIMEOUT)),
                    Some(libc::EOWNERDEAD) => {
                        let status = NtStatus::ABANDONED.0 + arguments.index;
                        return Ok(Some(NtStatus(status)));
                    }
                    _ => return Err(refused(error)),
                },
            }
        }
    }
}
