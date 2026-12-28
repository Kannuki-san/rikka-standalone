use std::ops::Range;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::memory::PAGE_SIZE;

const USER_MODE_ONLY: libc::c_int = 1;
const PROTOCOL: u64 = 0xaa;
const FEATURES: u64 = 1 << 13 | 1 << 15;
const WRITE_PROTECT_MODE: u64 = 2;
const IS_WRITTEN: u64 = 1 << 1;
const SCAN_PROTECTS_FOUND: u64 = 1;
const SCAN_WANTS_ASYNC: u64 = 1 << 1;

const START_PROTOCOL: libc::c_ulong = 0xc018_aa3f;
const REGISTER: libc::c_ulong = 0xc020_aa00;
const SCAN: libc::c_ulong = 0xc060_6610;

#[repr(C)]
struct Scan {
    size: u64,
    flags: u64,
    start: u64,
    end: u64,
    walk_end: u64,
    found: u64,
    found_len: u64,
    max_pages: u64,
    category_inverted: u64,
    category_mask: u64,
    category_anyof_mask: u64,
    return_mask: u64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Found {
    start: u64,
    end: u64,
    categories: u64,
}

struct Watch {
    faults: OwnedFd,
    pages: OwnedFd,
}

fn refused(_error: std::io::Error) -> NtStatus {
    NtStatus::NOT_SUPPORTED
}

fn checked(result: libc::c_long) -> Result<libc::c_long, NtStatus> {
    if result < 0 {
        Err(refused(std::io::Error::last_os_error()))
    } else {
        Ok(result)
    }
}

impl Watch {
    fn open() -> Result<Self, NtStatus> {
        let flags = libc::O_CLOEXEC | libc::O_NONBLOCK | USER_MODE_ONLY;
        let faults = checked(unsafe { libc::syscall(libc::SYS_userfaultfd, flags) })?;
        let faults = unsafe { OwnedFd::from_raw_fd(faults as i32) };
        let mut protocol = [PROTOCOL, FEATURES, 0];
        let started =
            unsafe { libc::ioctl(faults.as_raw_fd(), START_PROTOCOL, protocol.as_mut_ptr()) };
        checked(started.into())?;
        let pages = std::fs::File::open("/proc/self/pagemap").map_err(refused)?;
        Ok(Self {
            faults,
            pages: pages.into(),
        })
    }

    fn current() -> Result<&'static Self, NtStatus> {
        static CURRENT: OnceLock<Result<Watch, NtStatus>> = OnceLock::new();
        CURRENT
            .get_or_init(Self::open)
            .as_ref()
            .map_err(|&status| status)
    }

    fn scan(
        &self,
        range: &Range<usize>,
        found: &mut [Found],
        resets: bool,
    ) -> Result<usize, NtStatus> {
        let mut scan = Scan {
            size: size_of::<Scan>() as u64,
            flags: SCAN_WANTS_ASYNC | if resets { SCAN_PROTECTS_FOUND } else { 0 },
            start: range.start as u64,
            end: range.end as u64,
            walk_end: 0,
            found: found.as_mut_ptr() as u64,
            found_len: found.len() as u64,
            max_pages: 0,
            category_inverted: 0,
            category_mask: IS_WRITTEN,
            category_anyof_mask: 0,
            return_mask: IS_WRITTEN,
        };
        let count = unsafe { libc::ioctl(self.pages.as_raw_fd(), SCAN, &raw mut scan) };
        checked(count.into()).map(|count| count as usize)
    }
}

pub(super) fn begin(range: &Range<usize>) -> Result<(), NtStatus> {
    let watch = Watch::current()?;
    let mut wanted = [
        range.start as u64,
        range.len() as u64,
        WRITE_PROTECT_MODE,
        0,
    ];
    let registered =
        unsafe { libc::ioctl(watch.faults.as_raw_fd(), REGISTER, wanted.as_mut_ptr()) };
    checked(registered.into())?;
    forget(range)
}

pub(super) fn forget(range: &Range<usize>) -> Result<(), NtStatus> {
    Watch::current()?.scan(range, &mut [], true).map(drop)
}

pub(super) fn written(
    range: &Range<usize>,
    limit: usize,
    resets: bool,
) -> Result<Vec<usize>, NtStatus> {
    let watch = Watch::current()?;
    let mut pages = Vec::new();
    let mut at = range.start;
    while at < range.end && pages.len() < limit {
        let mut found = [Found::default(); 64];
        let count = watch.scan(&(at..range.end), &mut found, false)?;
        if count == 0 {
            break;
        }
        for run in &found[..count] {
            pages.extend((run.start as usize..run.end as usize).step_by(PAGE_SIZE));
            at = run.end as usize;
        }
    }
    pages.truncate(limit);
    if resets && let Some(last) = pages.last() {
        forget(&(range.start..last + PAGE_SIZE))?;
    }
    Ok(pages)
}
