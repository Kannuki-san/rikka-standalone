use core::ptr;

use super::process::{with_process, with_thread};
use super::system;
use crate::driver::UnicodeString;
use crate::exports::zw;
use crate::process::Process;
use crate::status::{NOT_FOUND, SUCCESS};
use crate::thread::Thread;

pub(super) unsafe extern "win64" fn command_line(
    process: *mut Process,
    to: *mut UnicodeString,
    room: u32,
    _flags: u32,
    needed: *mut u32,
) -> u32 {
    const COMMAND_LINE: u64 = 60;
    with_process(process, |handle| {
        let given = [handle, COMMAND_LINE, to as u64, room.into(), needed as u64];
        system::invoke(zw!("ZwQueryInformationProcess"), &given)
    })
}

pub(super) unsafe extern "win64" fn suspend(process: *mut Process) -> u32 {
    with_process(process, |handle| {
        system::invoke(zw!("ZwSuspendProcess"), &[handle])
    })
}

pub(super) unsafe extern "win64" fn resume(process: *mut Process) -> u32 {
    with_process(process, |handle| {
        system::invoke(zw!("ZwResumeProcess"), &[handle])
    })
}

pub(super) unsafe extern "win64" fn registers(thread: *mut Thread, to: *mut u8, _mode: u8) -> u32 {
    with_thread(thread, |handle| {
        system::invoke(zw!("ZwGetContextThread"), &[handle, to as u64])
    })
}

pub(super) unsafe extern "win64" fn set_registers(
    thread: *mut Thread,
    from: *const u8,
    _mode: u8,
) -> u32 {
    with_thread(thread, |handle| {
        system::invoke(zw!("ZwSetContextThread"), &[handle, from as u64])
    })
}

pub(super) unsafe extern "win64" fn alert(thread: *mut Thread, _mode: u8) -> u8 {
    with_thread(thread, |handle| {
        system::invoke(zw!("ZwAlertThread"), &[handle])
    });
    0
}

pub(super) unsafe extern "win64" fn machine(process: *const Process) -> u16 {
    const NARROW: u16 = 0x14c;
    const WIDE: u16 = 0x8664;
    if unsafe { Process::narrow_peb(process) } == 0 {
        WIDE
    } else {
        NARROW
    }
}

pub(super) unsafe extern "win64" fn signature_level(
    _process: *const Process,
    level_of_libraries: *mut u8,
) -> u8 {
    if let Some(level) = unsafe { level_of_libraries.as_mut() } {
        *level = 0;
    }
    0
}

pub(super) unsafe extern "win64" fn silo_of_job(_job: *mut u8, to: *mut *mut u8) -> u32 {
    unsafe { to.write(ptr::null_mut()) };
    NOT_FOUND
}

pub(super) unsafe extern "win64" fn reserve_quota(_process: *mut Process) -> u32 {
    SUCCESS
}

pub(super) extern "win64" fn name_of_silo() -> *const UnicodeString {
    static NOTHING: Name = Name(UnicodeString::EMPTY);
    &raw const NOTHING.0
}

struct Name(UnicodeString);

unsafe impl Sync for Name {}
