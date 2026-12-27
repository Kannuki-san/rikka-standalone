use std::arch::naked_asm;
use std::cell::RefCell;
use std::mem::offset_of;

use rikka_nt_abi::{Context, NtStatus};

use super::User;
use super::block::{KERNEL, ThreadBlock, USER};
use super::entry::{Frame, block_field, current_frame};
use super::instrumentation::redirected;
use crate::session::Session;

const ARGUMENTS_AT: u64 = 0x20;
const LENGTH_AT: u64 = 0x28;
const MACHINE_FRAME_AT: u64 = 0x30;
const FRAME_LEN: u64 = 0x60;

thread_local! {
    static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(naked)]
pub(super) unsafe extern "sysv64" fn enter_callback(stack: u64, routine: u64, target: u64) -> u32 {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "push qword ptr gs:[{kernel_stack}]",
        "push qword ptr gs:[{frame}]",
        "push qword ptr gs:[{callback}]",
        "mov gs:[{callback}], rsp",
        "mov gs:[{kernel_stack}], rsp",
        "mov r11, gs:[{user_base}]",
        "test r11, r11",
        "jz 2f",
        "wrfsbase r11",
        "2:",
        "mov byte ptr gs:[{selector}], {user}",
        "mov rsp, rdi",
        "mov r10, rsi",
        "jmp rdx",
        kernel_stack = const block_field(offset_of!(ThreadBlock, kernel_stack)),
        frame = const block_field(offset_of!(ThreadBlock, frame)),
        callback = const block_field(offset_of!(ThreadBlock, callback)),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        user = const USER,
        user_base = const block_field(offset_of!(ThreadBlock, user_base)),
    )
}

#[unsafe(naked)]
unsafe extern "sysv64" fn leave_callback(status: u32) -> ! {
    naked_asm!(
        "mov byte ptr gs:[{selector}], {kernel}",
        "mov eax, edi",
        "mov rsp, gs:[{callback}]",
        "pop qword ptr gs:[{callback}]",
        "pop qword ptr gs:[{frame}]",
        "pop qword ptr gs:[{kernel_stack}]",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
        kernel_stack = const block_field(offset_of!(ThreadBlock, kernel_stack)),
        frame = const block_field(offset_of!(ThreadBlock, frame)),
        callback = const block_field(offset_of!(ThreadBlock, callback)),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        kernel = const KERNEL,
    )
}

fn is_in_callback() -> bool {
    let callback: u64;
    unsafe {
        std::arch::asm!(
            "mov {}, gs:[{}]",
            out(reg) callback,
            const block_field(offset_of!(ThreadBlock, callback)),
            options(nostack, readonly, preserves_flags),
        );
    }
    callback != 0
}

/// Calls the routine `number` of the program's kernel callback table and
/// returns what it answered.
///
/// `arguments` writes the `len` bytes the routine is given, which may point
/// into themselves by the address it receives. User mode may call the kernel
/// again before this returns, so no lock may be held.
pub fn call_user(
    number: u32,
    len: usize,
    arguments: impl FnOnce(u64) -> Vec<u8>,
) -> Result<Vec<u8>, NtStatus> {
    let Some(frame) = current_frame() else {
        return Err(NtStatus::UNSUCCESSFUL);
    };
    let interrupted = frame.rsp;
    let arguments_at = (interrupted - 8 - len as u64) & !0xf;
    let stack = arguments_at - FRAME_LEN;
    let bytes = arguments(arguments_at);
    debug_assert!(bytes.len() <= len);
    User::new(arguments_at).write_all(&bytes)?;
    User::new(stack + ARGUMENTS_AT).write(arguments_at)?;
    User::new(stack + LENGTH_AT).write([bytes.len() as u32, number])?;
    User::new(stack + MACHINE_FRAME_AT).write([
        frame.rip,
        Context::CODE_SELECTOR.into(),
        Context::INITIAL_EFLAGS.into(),
        interrupted,
        Context::DATA_SELECTOR.into(),
    ])?;
    let dispatcher = Session::current().dispatchers.callback;
    let status = NtStatus(unsafe { enter_callback(stack, dispatcher, redirected(dispatcher)) });
    let answer = take_answer();
    if status.is_success() {
        Ok(answer)
    } else {
        Err(status)
    }
}

pub(super) fn take_answer() -> Vec<u8> {
    ANSWER.take()
}

pub(crate) fn return_from_callback(answer: Vec<u8>, status: NtStatus) -> NtStatus {
    const NO_CALLBACK_ACTIVE: NtStatus = NtStatus(0xc000_0258);
    if !is_in_callback() {
        return NO_CALLBACK_ACTIVE;
    }
    ANSWER.set(answer);
    unsafe { leave_callback(status.0) }
}

const _: () = assert!(size_of::<Frame>() % 16 == 0);
