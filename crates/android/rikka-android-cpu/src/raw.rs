use std::arch::asm;
use std::sync::atomic::AtomicU32;

const FUTEX_WAIT_PRIVATE: u64 = 128;
const FUTEX_WAKE_PRIVATE: u64 = 129;

pub(crate) unsafe fn call(number: libc::c_long, arguments: [u64; 4]) -> i64 {
    let result;
    let [first, second, third, fourth] = arguments;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            in("rdi") first,
            in("rsi") second,
            in("rdx") third,
            in("r10") fourth,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    result
}

pub(crate) fn wait(word: &AtomicU32, value: u32) {
    let arguments = [word.as_ptr() as u64, FUTEX_WAIT_PRIVATE, value.into(), 0];
    unsafe { call(libc::SYS_futex, arguments) };
}

pub(crate) fn wake(word: *const AtomicU32) {
    let arguments = [word as u64, FUTEX_WAKE_PRIVATE, i32::MAX as u64, 0];
    unsafe { call(libc::SYS_futex, arguments) };
}

pub(crate) fn thread_base() -> u64 {
    let base;
    unsafe { asm!("rdfsbase {}", out(reg) base, options(nomem, nostack, preserves_flags)) };
    base
}

pub(crate) fn thread_number() -> i32 {
    unsafe { call(libc::SYS_gettid, [0; 4]) as i32 }
}
