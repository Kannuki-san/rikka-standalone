use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub(crate) const NOT_FULL: u32 = 1;
pub(crate) const NOT_EMPTY: u32 = 1 << 1;

fn futex(
    word: &AtomicU32,
    operation: i32,
    value: u32,
    rest: Option<Duration>,
    bits: u32,
) -> io::Result<()> {
    let rest = rest.map(|rest| {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        let at = Duration::new(now.tv_sec as u64, now.tv_nsec as u32) + rest;
        libc::timespec {
            tv_sec: at.as_secs() as libc::time_t,
            tv_nsec: at.subsec_nanos().into(),
        }
    });
    let rest = rest.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let result = unsafe {
        libc::syscall(
            libc::SYS_futex,
            word.as_ptr(),
            operation,
            value,
            rest,
            std::ptr::null::<u32>(),
            bits,
        )
    };
    match result {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Lets whoever waits for any of the bits go on.
pub(crate) fn ring(word: &AtomicU32, bits: u32) {
    let before = word.fetch_or(bits, Ordering::Release);
    if !before & bits != 0 {
        let _ = futex(word, libc::FUTEX_WAKE_BITSET, i32::MAX as u32, None, bits);
    }
}

/// Waits until any of the bits is set, and takes them. Tells whether they came
/// in time.
pub(crate) fn wait(word: &AtomicU32, bits: u32, patience: Option<Duration>) -> bool {
    let deadline = patience.map(|patience| Instant::now() + patience);
    loop {
        let before = word.fetch_and(!bits, Ordering::Acquire);
        if before & bits != 0 {
            return true;
        }
        let rest = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
        if rest.is_some_and(|rest| rest.is_zero()) {
            return false;
        }
        let _ = futex(word, libc::FUTEX_WAIT_BITSET, before & !bits, rest, bits);
    }
}
