use std::arch::naked_asm;
use std::mem::offset_of;
use std::ops::Range;

use rikka_nt_abi::Context;

use super::block::{KERNEL, ThreadBlock, USER};
use super::entry::block_field;
use super::vectors::{PARTS, Vectors};

#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn run_guest(context: &Context) {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "sub rsp, 8",
        "mov gs:[{host_return}], rsp",
        "mov gs:[{kernel_stack}], rsp",
        "jmp {resume}",
        host_return = const block_field(offset_of!(ThreadBlock, host_return)),
        kernel_stack = const block_field(offset_of!(ThreadBlock, kernel_stack)),
        resume = sym go_on,
    )
}

#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn leave_guest() -> ! {
    naked_asm!(
        "mov byte ptr gs:[{is_blocking}], 0",
        "mov byte ptr gs:[{selector}], {kernel}",
        "cmp qword ptr gs:[{user_base}], 0",
        "je 2f",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "2:",
        "mov rsp, gs:[{host_return}]",
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
        user_base = const block_field(offset_of!(ThreadBlock, user_base)),
        kernel_base = const block_field(offset_of!(ThreadBlock, kernel_base)),
        host_return = const block_field(offset_of!(ThreadBlock, host_return)),
        is_blocking = const block_field(offset_of!(ThreadBlock, is_blocking)),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        kernel = const KERNEL,
    )
}

pub(crate) unsafe fn resume(context: &Context, vectors: Option<&Vectors>) -> ! {
    let vectors = vectors.map_or(std::ptr::null(), std::ptr::from_ref);
    unsafe {
        std::arch::asm!(
            "mov gs:[{}], {}",
            const block_field(offset_of!(ThreadBlock, vectors)),
            in(reg) vectors,
            options(nostack, preserves_flags),
        );
        go_on(context)
    }
}

#[unsafe(naked)]
pub(super) unsafe extern "sysv64" fn go_on(context: &Context) -> ! {
    naked_asm!(
        "mov gs:[{resuming}], rdi",
        "mov byte ptr gs:[{selector}], {user}",
        ".globl rikka_nt_resuming",
        ".hidden rikka_nt_resuming",
        "rikka_nt_resuming:",
        "mov r11, gs:[{requests}]",
        "cmp dword ptr [r11], 0",
        "jne 2f",
        "mov r11, gs:[{user_base}]",
        "test r11, r11",
        "jz 3f",
        "wrfsbase r11",
        "3:",
        "mov r11, gs:[{vectors}]",
        "test r11, r11",
        "jz 5f",
        "mov eax, {vector_parts}",
        "xor edx, edx",
        "xrstor64 [r11]",
        "5:",
        "fxrstor64 [rdi + {floating}]",
        "push {data}",
        "push qword ptr [rdi + {rsp}]",
        "mov eax, [rdi + {eflags}]",
        "push rax",
        "movzx eax, word ptr [rdi + {cs}]",
        "mov ecx, {code}",
        "cmp eax, {narrow_code}",
        "cmovne eax, ecx",
        "push rax",
        "push qword ptr [rdi + {rip}]",
        "mov rax, [rdi + {rax}]",
        "mov rcx, [rdi + {rcx}]",
        "mov rdx, [rdi + {rdx}]",
        "mov rbx, [rdi + {rbx}]",
        "mov rbp, [rdi + {rbp}]",
        "mov rsi, [rdi + {rsi}]",
        "mov r8, [rdi + {r8}]",
        "mov r9, [rdi + {r8} + 0x08]",
        "mov r10, [rdi + {r8} + 0x10]",
        "mov r11, [rdi + {r8} + 0x18]",
        "mov r12, [rdi + {r8} + 0x20]",
        "mov r13, [rdi + {r8} + 0x28]",
        "mov r14, [rdi + {r8} + 0x30]",
        "mov r15, [rdi + {r8} + 0x38]",
        "mov rdi, [rdi + {rdi}]",
        "iretq",
        ".globl rikka_nt_resumed",
        ".hidden rikka_nt_resumed",
        "rikka_nt_resumed:",
        "2:",
        "mov byte ptr gs:[{selector}], {kernel}",
        "cmp qword ptr gs:[{user_base}], 0",
        "je 4f",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "4:",
        "push rdi",
        "mov rbx, rsp",
        "and rsp, -16",
        "call {attend}",
        "mov rsp, rbx",
        "pop rdi",
        "jmp {resume}",
        floating = const offset_of!(Context, floating),
        data = const Context::DATA_SELECTOR,
        code = const Context::CODE_SELECTOR,
        narrow_code = const Context::NARROW_CODE_SELECTOR,
        cs = const offset_of!(Context, cs),
        user_base = const block_field(offset_of!(ThreadBlock, user_base)),
        kernel_base = const block_field(offset_of!(ThreadBlock, kernel_base)),
        eflags = const offset_of!(Context, eflags),
        rsp = const offset_of!(Context, rsp),
        rip = const offset_of!(Context, rip),
        rax = const offset_of!(Context, rax),
        rcx = const offset_of!(Context, rcx),
        rdx = const offset_of!(Context, rdx),
        rbx = const offset_of!(Context, rbx),
        rbp = const offset_of!(Context, rbp),
        rsi = const offset_of!(Context, rsi),
        rdi = const offset_of!(Context, rdi),
        r8 = const offset_of!(Context, r8),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        resuming = const block_field(offset_of!(ThreadBlock, resuming)),
        requests = const block_field(offset_of!(ThreadBlock, requests)),
        attend = sym super::interrupt::attend_resuming,
        resume = sym go_on,
        vectors = const block_field(offset_of!(ThreadBlock, vectors)),
        vector_parts = const PARTS,
        kernel = const KERNEL,
        user = const USER,
    )
}

unsafe extern "C" {
    static rikka_nt_resuming: u8;
    static rikka_nt_resumed: u8;
}

pub(super) fn resuming_range() -> Range<u64> {
    &raw const rikka_nt_resuming as u64..&raw const rikka_nt_resumed as u64
}
