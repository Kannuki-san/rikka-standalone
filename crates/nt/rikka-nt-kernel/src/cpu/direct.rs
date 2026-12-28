use std::arch::naked_asm;
use std::io;
use std::mem::offset_of;

use super::block::ThreadBlock;
use super::entry::block_field;

const SET_DISPATCH: libc::c_int = 59;
const DISPATCH_ON: libc::c_ulong = 1;
const RESTORER: libc::c_ulong = 0x0400_0000;
const SIGNAL_SET_LEN: usize = 8;
const RESTORER_LEN: libc::c_ulong = 16;

pub(super) type Handler =
    unsafe extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void);

#[repr(C)]
struct KernelAction {
    handler: Handler,
    flags: libc::c_ulong,
    restorer: unsafe extern "C" fn(),
    mask: u64,
}

#[unsafe(naked)]
unsafe extern "C" fn restore() {
    naked_asm!(".balign 16", "mov eax, 15", "syscall", "ud2", ".balign 16")
}

pub(super) fn handle_signal(signal: libc::c_int, handler: Handler) -> io::Result<()> {
    let flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
    let action = KernelAction {
        handler,
        flags: flags as libc::c_ulong | RESTORER,
        restorer: restore,
        mask: 0,
    };
    let result = unsafe {
        libc::syscall(
            libc::SYS_rt_sigaction,
            signal,
            &raw const action,
            std::ptr::null_mut::<KernelAction>(),
            SIGNAL_SET_LEN,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn catch_direct_calls() -> io::Result<DirectCalls> {
    let selector: u64;
    unsafe {
        std::arch::asm!(
            "mov {}, gs:[0x30]",
            out(reg) selector,
            options(nostack, readonly, preserves_flags),
        );
    }
    let selector =
        selector.wrapping_add_signed(block_field(offset_of!(ThreadBlock, selector)).into());
    let result = unsafe {
        libc::prctl(
            SET_DISPATCH,
            DISPATCH_ON,
            restore as *const () as libc::c_ulong,
            RESTORER_LEN,
            selector,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(DirectCalls(()))
}

#[derive(Debug)]
pub(crate) struct DirectCalls(());

impl Drop for DirectCalls {
    fn drop(&mut self) {
        let nothing: libc::c_ulong = 0;
        unsafe { libc::prctl(SET_DISPATCH, nothing, nothing, nothing, nothing) };
    }
}
