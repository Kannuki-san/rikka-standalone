use std::arch::naked_asm;
use std::mem::offset_of;
use std::ops::Range;

use rikka_nt_abi::{Context, NtStatus};

use super::User;
use super::block::{KERNEL, ThreadBlock, USER};
use super::callback::enter_callback;
use super::driver::RETURN;
use super::entry::{Frame, SERVICE_COUNT, Way, block_field, services};
use crate::shared_data::{COMPAT_PAGE, ENTRY_POINTER};

pub(crate) const COMPAT_POINTER: u32 = ENTRY_POINTER + 8;
const RETURN_AT: u32 = 0x10;

pub(super) const STUB_LEN: usize = 12;

fn far_jump() -> [u8; 7] {
    let [a, b, c, d] = COMPAT_PAGE.to_le_bytes();
    let [low, high] = Context::CODE_SELECTOR.to_le_bytes();
    [0xea, a, b, c, d, low, high]
}

pub(super) fn stub(number: u32) -> [u8; STUB_LEN] {
    const LOAD: u8 = 0xb8;
    let mut code = [LOAD; STUB_LEN];
    code[1..5].copy_from_slice(&number.to_le_bytes());
    code[5..].copy_from_slice(&far_jump());
    code
}

pub(crate) fn page() -> Vec<u8> {
    const JUMP_THROUGH: [u8; 3] = [0xff, 0x24, 0x25];
    const PUSH_ANSWER: u8 = 0x50;
    const PADDING: u8 = 0xcc;
    let mut code = [&JUMP_THROUGH[..], &COMPAT_POINTER.to_le_bytes()].concat();
    code.resize(RETURN_AT as usize, PADDING);
    code.extend([PUSH_ANSWER; 2]);
    code.extend(stub(RETURN));
    code
}

pub(crate) fn compat_address() -> u64 {
    compat_entry as *const () as u64
}

#[unsafe(naked)]
unsafe extern "C" fn compat_entry() {
    naked_asm!(
        "mov r11d, esp",
        "mov rsp, gs:[{kernel_stack}]",
        "mov byte ptr gs:[{selector}], {kernel}",
        "sub rsp, {frame_len}",
        "and eax, {number_mask}",
        "mov [rsp + {number}], rax",
        "mov [rsp + {rbx}], rbx",
        "mov [rsp + {rbx} + 0x08], rbp",
        "mov [rsp + {rbx} + 0x10], rsi",
        "mov [rsp + {rbx} + 0x18], rdi",
        "mov [rsp + {rbx} + 0x20], r12",
        "mov [rsp + {rbx} + 0x28], r13",
        "mov [rsp + {rbx} + 0x30], r14",
        "mov [rsp + {rbx} + 0x38], r15",
        "mov ecx, [r11]",
        "add r11, 4",
        "mov [rsp + {rip}], rcx",
        "mov [rsp + {rsp}], r11",
        "mov dword ptr [rsp + {way}], {narrow_stub}",
        "stmxcsr [rsp + {mxcsr}]",
        "mov gs:[{frame}], rsp",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "mov rdi, rsp",
        "lea r11, [rip + {services}]",
        "call [r11 + rax * 8]",
        "3:",
        "mov rbx, [rsp + {rbx}]",
        "mov rbp, [rsp + {rbx} + 0x08]",
        "mov rsi, [rsp + {rbx} + 0x10]",
        "mov rdi, [rsp + {rbx} + 0x18]",
        "mov r12, [rsp + {rbx} + 0x20]",
        "mov r13, [rsp + {rbx} + 0x28]",
        "mov r14, [rsp + {rbx} + 0x30]",
        "mov r15, [rsp + {rbx} + 0x38]",
        "mov rdx, rax",
        "shr rdx, 32",
        "mov ecx, [rsp + {rip}]",
        "mov gs:[{far_target}], ecx",
        "mov r11, gs:[{user_base}]",
        "wrfsbase r11",
        "mov byte ptr gs:[{selector}], {user}",
        ".globl rikka_nt_compat_leaving",
        ".hidden rikka_nt_compat_leaving",
        "rikka_nt_compat_leaving:",
        "mov r11, gs:[{requests}]",
        "cmp dword ptr [r11], 0",
        "jne 4f",
        "mov rsp, [rsp + {rsp}]",
        "jmp fword ptr gs:[{far_target}]",
        ".globl rikka_nt_compat_left",
        ".hidden rikka_nt_compat_left",
        "rikka_nt_compat_left:",
        "4:",
        "mov byte ptr gs:[{selector}], {kernel}",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "mov rdi, rsp",
        "mov rsi, rax",
        "call {attend}",
        "jmp 3b",
        user_base = const block_field(offset_of!(ThreadBlock, user_base)),
        kernel_base = const block_field(offset_of!(ThreadBlock, kernel_base)),
        kernel_stack = const block_field(offset_of!(ThreadBlock, kernel_stack)),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        far_target = const block_field(offset_of!(ThreadBlock, far_target)),
        frame = const block_field(offset_of!(ThreadBlock, frame)),
        requests = const block_field(offset_of!(ThreadBlock, requests)),
        kernel = const KERNEL,
        user = const USER,
        frame_len = const size_of::<Frame>(),
        number = const offset_of!(Frame, number),
        rbx = const offset_of!(Frame, rbx),
        rsp = const offset_of!(Frame, rsp),
        rip = const offset_of!(Frame, rip),
        mxcsr = const offset_of!(Frame, mxcsr),
        way = const offset_of!(Frame, way),
        narrow_stub = const Way::NarrowStub as u32,
        number_mask = const SERVICE_COUNT - 1,
        services = sym services::TABLE,
        attend = sym super::interrupt::attend,
    )
}

pub(super) fn way_out() -> (Range<u64>, u64) {
    unsafe extern "C" {
        static rikka_nt_compat_leaving: u8;
        static rikka_nt_compat_left: u8;
    }
    let left = &raw const rikka_nt_compat_left as u64;
    (&raw const rikka_nt_compat_leaving as u64..left, left)
}

#[unsafe(naked)]
unsafe extern "C" fn enter_compat() {
    naked_asm!(
        "mov r11, gs:[{frame}]",
        "mov r12, [r11 + {rbx} + 0x20]",
        "mov r13, [r11 + {rbx} + 0x28]",
        "mov r14, [r11 + {rbx} + 0x30]",
        "mov r15, [r11 + {rbx} + 0x38]",
        "jmp fword ptr gs:[{far_target}]",
        frame = const block_field(offset_of!(ThreadBlock, frame)),
        rbx = const offset_of!(Frame, rbx),
        far_target = const block_field(offset_of!(ThreadBlock, far_target)),
    )
}

pub(super) fn call(frame: &Frame, function: u32, arguments: &[u64]) -> Result<NtStatus, NtStatus> {
    const WORD: u64 = size_of::<u32>() as u64;
    let below = frame.rsp - WORD * (arguments.len() + 1) as u64;
    let stack = (below & !0xf) - WORD;
    let mut words = vec![COMPAT_PAGE + RETURN_AT];
    words.extend(arguments.iter().map(|argument| *argument as u32));
    User::new(stack).write_all(&words)?;
    unsafe {
        std::arch::asm!(
            "mov gs:[{}], {:e}",
            const block_field(offset_of!(ThreadBlock, far_target)),
            in(reg) function,
            options(nostack, preserves_flags),
        );
        let enter = enter_compat as *const () as u64;
        Ok(NtStatus(enter_callback(stack, enter, enter)))
    }
}
