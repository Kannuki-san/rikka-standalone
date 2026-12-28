use std::io;
use std::ops::Range;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

const PAGE: u64 = 4096;
const SPACE: u64 = 1 << 47;
const LEN: usize = (SPACE / PAGE / 8) as usize;
const BITS: u64 = u64::BITS as u64;

/// One bit for each page of the process, on where instructions for ARM64 lie.
/// Only what is written takes memory.
static PAGES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn reserve() -> io::Result<()> {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
    let protection = libc::PROT_READ | libc::PROT_WRITE;
    let pages = unsafe { libc::mmap(ptr::null_mut(), LEN, protection, flags, -1, 0) };
    if pages == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    PAGES.store(pages as u64, Ordering::Release);
    Ok(())
}

fn word(page: u64) -> &'static AtomicU64 {
    let pages = PAGES.load(Ordering::Acquire) as *mut u64;
    unsafe { AtomicU64::from_ptr(pages.add((page / BITS) as usize)) }
}

/// Whether instructions for ARM64 lie at an address. Signal handlers ask too.
pub(crate) extern "C" fn contain(address: u64) -> bool {
    let page = address / PAGE;
    address < SPACE
        && PAGES.load(Ordering::Acquire) != 0
        && word(page).load(Ordering::Relaxed) >> (page % BITS) & 1 != 0
}

/// Says whether pages hold instructions, and returns whether some did.
pub(crate) fn mark(range: &Range<u64>, holds_code: bool) -> bool {
    let end = range.end.min(SPACE).div_ceil(PAGE);
    let mut page = range.start / PAGE;
    let mut held_code = false;
    while page < end {
        let next = ((page / BITS + 1) * BITS).min(end);
        let mask = (u64::MAX >> (BITS - (next - page))) << (page % BITS);
        let word = word(page);
        let before = word.load(Ordering::Relaxed);
        held_code |= before & mask != 0;
        if holds_code {
            word.fetch_or(mask, Ordering::Release);
        } else if before & mask != 0 {
            word.fetch_and(!mask, Ordering::Release);
        }
        page = next;
    }
    held_code
}
