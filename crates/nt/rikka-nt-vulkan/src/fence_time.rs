use std::ffi::c_void;
use std::io;
use std::os::fd::BorrowedFd;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::ioctl::{self, Ioctl, IoctlOutput, Opcode};

const SIGNALLED: i32 = 1;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct FenceInformation {
    object: [u8; 32],
    driver: [u8; 32],
    status: i32,
    flags: u32,
    nanoseconds: u64,
}

#[derive(Debug, Default)]
#[repr(C)]
struct FileInformation {
    name: [u8; 32],
    status: i32,
    flags: u32,
    count: u32,
    padding: u32,
    fences: u64,
}

struct Ask<'a>(&'a mut FileInformation);

unsafe impl Ioctl for Ask<'_> {
    type Output = ();

    const IS_MUTATING: bool = true;

    fn opcode(&self) -> Opcode {
        ioctl::opcode::read_write::<FileInformation>(b'>', 4)
    }

    fn as_ptr(&mut self) -> *mut c_void {
        (&raw mut *self.0).cast()
    }

    unsafe fn output_from_ptr(_: IoctlOutput, _: *mut c_void) -> rustix::io::Result<Self::Output> {
        Ok(())
    }
}

pub(crate) fn finished_at(file: BorrowedFd<'_>) -> Option<Duration> {
    let mut fence = FenceInformation::default();
    let mut asked = FileInformation {
        count: 1,
        fences: (&raw mut fence) as u64,
        ..FileInformation::default()
    };
    unsafe { ioctl::ioctl(file, Ask(&mut asked)) }.ok()?;
    let is_told = asked.status == SIGNALLED && fence.nanoseconds != 0;
    is_told.then(|| Duration::from_nanos(fence.nanoseconds))
}

pub(crate) fn wait(file: BorrowedFd<'_>, patience: Duration) -> io::Result<()> {
    let patience = Timespec {
        tv_sec: patience.as_secs() as i64,
        tv_nsec: patience.subsec_nanos().into(),
    };
    let mut files = [PollFd::from_borrowed_fd(file, PollFlags::IN)];
    poll(&mut files, Some(&patience))?;
    Ok(())
}
