use std::arch::naked_asm;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::raw;
use crate::thread::{SLOT, Thread};

const SIGNAL_COUNT: usize = 65;
const MASK_LEN: u64 = 8;
const RESTORER: u64 = 0x0400_0000;
const FAULTS: [i32; 6] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGFPE,
    libc::SIGILL,
    libc::SIGTRAP,
    libc::SIGSYS,
];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Action {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

static HANDLERS: [AtomicU64; SIGNAL_COUNT] = [const { AtomicU64::new(0) }; SIGNAL_COUNT];

/// Undoes what the host's runtime set up, for the program begins as if nothing
/// had run before it.
pub(crate) fn reset() {
    let action = Action::default();
    for signal in 1..SIGNAL_COUNT as u64 {
        let arguments = [signal, &raw const action as u64, 0, MASK_LEN];
        unsafe { raw::call(libc::SYS_rt_sigaction, arguments) };
    }
    let stack = libc::stack_t {
        ss_sp: std::ptr::null_mut(),
        ss_flags: libc::SS_DISABLE,
        ss_size: 0,
    };
    unsafe { libc::sigaltstack(&stack, std::ptr::null_mut()) };
}

/// Stands where the program's C library asks the kernel to set a handler.
#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn set_action_entry() {
    naked_asm!("call {}", "ret", sym set_action)
}

unsafe extern "sysv64" fn set_action(
    signal: u64,
    new: *const Action,
    old: *mut Action,
    mask_len: u64,
) -> i64 {
    const IGNORE: u64 = libc::SIG_IGN as u64;
    let Some(handler) = HANDLERS.get(signal as usize) else {
        let arguments = [signal, new as u64, old as u64, mask_len];
        return unsafe { raw::call(libc::SYS_rt_sigaction, arguments) };
    };
    let before = handler.load(Ordering::Acquire);
    let mut action;
    let mut wanted = new;
    if let Some(new) = unsafe { new.as_ref() } {
        action = *new;
        if action.handler > IGNORE {
            handler.store(action.handler, Ordering::Release);
            action.handler = handle as *const () as u64;
            if action.flags & RESTORER == 0 {
                action.flags |= RESTORER;
                action.restorer = restore as *const () as u64;
            }
        }
        wanted = &raw const action;
    }
    let arguments = [signal, wanted as u64, old as u64, mask_len];
    let result = unsafe { raw::call(libc::SYS_rt_sigaction, arguments) };
    if result < 0 {
        handler.store(before, Ordering::Release);
    } else if let Some(old) = unsafe { old.as_mut() }
        && old.handler == handle as *const () as u64
    {
        old.handler = before;
    }
    result
}

#[unsafe(naked)]
unsafe extern "sysv64" fn restore() {
    naked_asm!("mov eax, {}", "syscall", const libc::SYS_rt_sigreturn)
}

/// Runs a handler of the program with the program's own thread state, wherever
/// the signal found the thread.
#[unsafe(naked)]
unsafe extern "sysv64" fn handle() {
    naked_asm!(
        "push rbx",
        "xor ebx, ebx",
        "mov rax, fs:[0]",
        "cmp rax, fs:[16]",
        "jne 2f",
        "mov rbx, rax",
        "mov rax, fs:[{slot}]",
        "test rax, rax",
        "jz 4f",
        "mov rax, [rax + {guest_base}]",
        "wrfsbase rax",
        "2:",
        "mov eax, edi",
        "lea r11, [rip + {handlers}]",
        "call [r11 + rax * 8]",
        "test rbx, rbx",
        "jz 3f",
        "wrfsbase rbx",
        "3:",
        "pop rbx",
        "ret",
        "4:",
        "call {divert}",
        "pop rbx",
        "ret",
        slot = const SLOT,
        guest_base = const offset_of!(Thread, guest_base),
        handlers = sym HANDLERS,
        divert = sym divert,
    )
}

/// Hands a signal that found a thread of the host to the program's first
/// thread, and keeps this thread from getting any more.
unsafe extern "sysv64" fn divert(
    signal: i32,
    info: *const libc::siginfo_t,
    context: *mut libc::ucontext_t,
) {
    unsafe {
        if FAULTS.contains(&signal) && (*info).si_code > 0 {
            let action = Action::default();
            let arguments = [signal as u64, &raw const action as u64, 0, MASK_LEN];
            raw::call(libc::SYS_rt_sigaction, arguments);
            return;
        }
        let mask = &raw mut (*context).uc_sigmask;
        mask.cast::<u64>().write(u64::MAX);
        let process = raw::call(libc::SYS_getpid, [0; 4]) as u64;
        raw::call(libc::SYS_tgkill, [process, process, signal as u64, 0]);
    }
}
