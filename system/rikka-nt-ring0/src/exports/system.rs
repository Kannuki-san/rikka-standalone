use core::arch::naked_asm;
use core::ptr;

use rikka_nt_ring0_abi::{SYSTEM_CALL_WAITS, SYSTEM_CALLS, SystemCall};

use super::security::Descriptor;
use super::{kernel, tokens, watching};
use crate::dispatcher::{self, Header, kind};
use crate::status::NO_TOKEN;
use crate::thread::Thread;
use crate::{machine, object};

const THIS_THREAD: u64 = u64::MAX - 1;
const MOST_ARGUMENTS: usize = 12;

unsafe fn wait_for_own(handle: u64, timeout: *const i64) -> u32 {
    match object::find(handle, ptr::null()) {
        Ok((found, _)) => unsafe {
            let status = kernel::wait_for_one(found.cast().as_ptr(), 0, 0, 0, timeout);
            object::dereference(found);
            status
        },
        Err(status) => status,
    }
}

unsafe fn answer_here(index: u64, arguments: *const u64) -> Option<u32> {
    const CLOSE: u64 = index_of("ZwClose") as u64;
    const WAIT: u64 = index_of("ZwWaitForSingleObject") as u64;
    const SECURE: u64 = index_of("ZwSetSecurityObject") as u64;
    const OPEN_TOKEN: u64 = index_of("ZwOpenThreadToken") as u64;
    const OPEN_TOKEN_EXTENDED: u64 = index_of("ZwOpenThreadTokenEx") as u64;
    const CHANGE_THREAD: u64 = index_of("ZwSetInformationThread") as u64;
    let argument = |index: usize| unsafe { arguments.add(index).read() };
    let first = argument(0);
    let is_own = object::is_own(first);
    let is_own_thread =
        is_own || first == THIS_THREAD && unsafe { Thread::is_of_system(Thread::current()) };
    match index {
        CLOSE if is_own => Some(object::close(first).err().unwrap_or(0)),
        CLOSE => {
            watching::end_of(first);
            None
        }
        WAIT if is_own => Some(unsafe { wait_for_own(first, argument(2) as *const i64) }),
        SECURE if is_own => Some(match object::find(first, ptr::null()) {
            Ok((found, _)) => unsafe {
                let descriptor = argument(2) as *const Descriptor;
                let status = tokens::set_object_security(found, 0, descriptor);
                object::dereference(found);
                status
            },
            Err(status) => status,
        }),
        OPEN_TOKEN | OPEN_TOKEN_EXTENDED if is_own_thread => Some(NO_TOKEN),
        CHANGE_THREAD if is_own_thread => Some(0),
        _ => None,
    }
}

unsafe extern "win64" fn call(index: u64, arguments: *const u64) -> u32 {
    unsafe {
        if let Some(status) = answer_here(index, arguments) {
            return status;
        }
        let mut waiting = SystemCall::default();
        let event = (&raw mut waiting.event).cast::<Header>();
        Header::begin(event, kind::NOTIFICATION_EVENT, 0);
        let token = &raw mut waiting;
        let status = machine::call_system(index, arguments as u64, token as u64);
        if status != SYSTEM_CALL_WAITS {
            return status as u32;
        }
        dispatcher::wait(&[event], false, ptr::null_mut(), None);
        (&raw const (*token).status).read_volatile() as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SystemCallNumber(u32);

impl SystemCallNumber {
    pub(crate) const fn of(name: &str) -> Self {
        Self(index_of(name))
    }
}

macro_rules! zw {
    ($name:literal) => {
        const { $crate::exports::SystemCallNumber::of($name) }
    };
}
pub(crate) use zw;

pub(crate) fn invoke(service: SystemCallNumber, given: &[u64]) -> u32 {
    let mut arguments = [0; MOST_ARGUMENTS];
    arguments[..given.len()].copy_from_slice(given);
    unsafe { call(service.0.into(), arguments.as_ptr()) }
}

pub(crate) unsafe fn finish(token: u64, status: u64) {
    let waiting = token as *mut SystemCall;
    unsafe {
        (&raw mut (*waiting).status).write_volatile(status);
        dispatcher::set_signal((&raw mut (*waiting).event).cast(), 1);
    }
}

#[unsafe(naked)]
unsafe extern "win64" fn enter() -> u32 {
    naked_asm!(
        "mov [rsp + 8], rcx",
        "mov [rsp + 16], rdx",
        "mov [rsp + 24], r8",
        "mov [rsp + 32], r9",
        "mov ecx, eax",
        "lea rdx, [rsp + 8]",
        "sub rsp, 40",
        "call {call}",
        "add rsp, 40",
        "ret",
        call = sym call,
    )
}

#[unsafe(naked)]
pub(super) unsafe extern "win64" fn stub<const INDEX: u32>() -> u32 {
    naked_asm!(
        "mov eax, {index}",
        "jmp {enter}",
        index = const INDEX,
        enter = sym enter,
    )
}

pub(super) const fn index_of(name: &str) -> u32 {
    let name = name.as_bytes();
    let mut index = 0;
    while index < SYSTEM_CALLS.len() {
        let known = SYSTEM_CALLS[index].as_bytes();
        let mut at = 0;
        while at < known.len() && known.len() == name.len() && known[at] == name[at] {
            at += 1;
        }
        if at == known.len() {
            return index as u32;
        }
        index += 1;
    }
    panic!("unknown system call")
}
