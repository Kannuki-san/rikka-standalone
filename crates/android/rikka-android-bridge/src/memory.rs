use std::arch::asm;

use crate::loader::translator;
use crate::pages;

/// What only ARM64 has: checks of jumps and tags of memory.
const FOREIGN_PROTECTION: u64 = 0x10 | 0x20;
const EXECUTABLE: u64 = libc::PROT_EXEC as u64;
const FAILED: u64 = -4095_i64 as u64;

/// Calls the kernel. Failures are the negative numbers of errors.
pub(crate) unsafe fn call(number: i64, arguments: [u64; 6]) -> u64 {
    let result;
    let [first, second, third, fourth, fifth, sixth] = arguments;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            in("rdi") first,
            in("rsi") second,
            in("rdx") third,
            in("r10") fourth,
            in("r8") fifth,
            in("r9") sixth,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    result
}

pub(crate) const fn has_failed(result: u64) -> bool {
    result >= FAILED
}

/// The pages of a range hold others than before.
fn changed(start: u64, len: u64, holds_code: bool) {
    let range = start..start.saturating_add(len.next_multiple_of(4096));
    if pages::mark(&range, holds_code) {
        translator().invalidate(range);
    }
}

/// Instructions for ARM64 are only read here, which lets the processor refuse
/// to run them.
pub(crate) unsafe fn map(mut arguments: [u64; 6]) -> u64 {
    let [_, len, protection, ..] = arguments;
    arguments[2] = protection & !(EXECUTABLE | FOREIGN_PROTECTION);
    let start = unsafe { call(libc::SYS_mmap, arguments) };
    if !has_failed(start) {
        changed(start, len, protection & EXECUTABLE != 0);
    }
    start
}

pub(crate) unsafe fn protect(mut arguments: [u64; 6]) -> u64 {
    let [start, len, protection, ..] = arguments;
    arguments[2] = protection & !(EXECUTABLE | FOREIGN_PROTECTION);
    let result = unsafe { call(libc::SYS_mprotect, arguments) };
    if result == 0 {
        changed(start, len, protection & EXECUTABLE != 0);
    }
    result
}

pub(crate) unsafe fn unmap(arguments: [u64; 6]) -> u64 {
    changed(arguments[0], arguments[1], false);
    unsafe { call(libc::SYS_munmap, arguments) }
}
