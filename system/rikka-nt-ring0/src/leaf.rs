use core::arch::global_asm;

use rikka_nt_executive::unwind::{Context, STACK};

const SOURCE: usize = 6;
const TARGET: usize = 7;
const KEPT_SOURCE: usize = 10;
const KEPT_TARGET: usize = 11;
const DIRECTION: u32 = 1 << 10;

unsafe extern "C" {
    static leaves_begin: u8;
    static leaves_end: u8;
}

unsafe extern "win64" {
    #[link_name = "leaf_copy"]
    pub(crate) fn copy(to: *mut u8, from: *const u8, len: usize) -> *mut u8;
    #[link_name = "leaf_fill"]
    pub(crate) fn fill(to: *mut u8, value: u32, len: usize) -> *mut u8;
    #[link_name = "leaf_fill_backwards"]
    pub(crate) fn fill_backwards(to: *mut u8, len: usize, value: u8);
    #[link_name = "leaf_clear"]
    pub(crate) fn clear(to: *mut u8, len: usize);
    #[link_name = "leaf_compare"]
    pub(crate) fn compare(first: *const u8, second: *const u8, len: usize) -> i32;
    #[link_name = "leaf_equal_len"]
    pub(crate) fn equal_len(first: *const u8, second: *const u8, len: usize) -> usize;
}

global_asm!(
    ".globl leaves_begin, leaves_end, leaf_copy, leaf_fill, leaf_fill_backwards",
    ".globl leaf_clear, leaf_compare, leaf_equal_len",
    "leaves_begin:",
    "leaf_copy:",
    "mov rax, rcx",
    "mov r10, rsi",
    "mov r11, rdi",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    "sub rdx, rdi",
    "neg rdx",
    "cmp rdx, r8",
    "jb 2f",
    "rep movsb",
    "jmp 3f",
    "2:",
    "lea rdi, [rdi + rcx - 1]",
    "lea rsi, [rsi + rcx - 1]",
    "std",
    "rep movsb",
    "cld",
    "3:",
    "mov rsi, r10",
    "mov rdi, r11",
    "ret",
    "leaf_clear:",
    "mov r8, rdx",
    "xor edx, edx",
    "jmp leaf_fill",
    "leaf_fill_backwards:",
    "xchg rdx, r8",
    "leaf_fill:",
    "mov r10, rsi",
    "mov r11, rdi",
    "mov r9, rcx",
    "mov rdi, rcx",
    "mov eax, edx",
    "mov rcx, r8",
    "rep stosb",
    "mov rax, r9",
    "mov rdi, r11",
    "ret",
    "leaf_compare:",
    "mov r10, rsi",
    "mov r11, rdi",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    "xor eax, eax",
    "cmp eax, eax",
    "repe cmpsb",
    "je 4f",
    "movzx eax, byte ptr [rdi - 1]",
    "movzx ecx, byte ptr [rsi - 1]",
    "sub eax, ecx",
    "4:",
    "mov rsi, r10",
    "mov rdi, r11",
    "ret",
    "leaf_equal_len:",
    "mov r10, rsi",
    "mov r11, rdi",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    "xor eax, eax",
    "cmp eax, eax",
    "repe cmpsb",
    "mov rax, r8",
    "je 5f",
    "sub rax, rcx",
    "dec rax",
    "5:",
    "mov rsi, r10",
    "mov rdi, r11",
    "ret",
    "leaves_end:",
);

pub(crate) unsafe fn leave(context: &mut Context) -> bool {
    let start = &raw const leaves_begin as u64;
    let end = &raw const leaves_end as u64;
    if !(start..end).contains(&context.rip) {
        return false;
    }
    let registers = &mut context.registers;
    registers[SOURCE] = registers[KEPT_SOURCE];
    registers[TARGET] = registers[KEPT_TARGET];
    context.processor_flags &= !DIRECTION;
    unsafe { context.rip = (registers[STACK] as *const u64).read() };
    registers[STACK] += size_of::<u64>() as u64;
    true
}
