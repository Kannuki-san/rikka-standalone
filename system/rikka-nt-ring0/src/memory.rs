use core::arch::global_asm;
use core::ptr::NonNull;

use rikka_nt_executive::{PageSource, Pool, Tag};

use crate::level::Spin;
use crate::space::{self, Rights};

struct SystemPages;

unsafe impl PageSource for SystemPages {
    fn take(&mut self, pages: usize) -> Option<NonNull<u8>> {
        space::take(pages, Rights::DATA)
    }

    fn give_back(&mut self, first: NonNull<u8>) -> Option<usize> {
        space::give_back(first)
    }
}

static POOL: Spin<Pool<SystemPages>> = Spin::new(Pool::new(SystemPages));

pub(crate) fn take(len: usize, tag: Tag) -> Option<NonNull<u8>> {
    POOL.lock().take(len, tag)
}

pub(crate) unsafe fn give_back(block: NonNull<u8>) -> bool {
    unsafe { POOL.lock().give_back(block) }
}

global_asm!(
    ".globl memcpy, memmove, memset, memcmp, bcmp",
    "memcpy:",
    "mov rax, rdi",
    "mov rcx, rdx",
    "rep movsb",
    "ret",
    "memmove:",
    "mov rax, rdi",
    "mov rcx, rdx",
    "mov r8, rdi",
    "sub r8, rsi",
    "cmp r8, rdx",
    "jb 2f",
    "rep movsb",
    "ret",
    "2:",
    "lea rdi, [rdi + rcx - 1]",
    "lea rsi, [rsi + rcx - 1]",
    "std",
    "rep movsb",
    "cld",
    "ret",
    "memset:",
    "mov r8, rdi",
    "mov eax, esi",
    "mov rcx, rdx",
    "rep stosb",
    "mov rax, r8",
    "ret",
    "memcmp:",
    "bcmp:",
    "xor eax, eax",
    "mov rcx, rdx",
    "cmp rcx, rcx",
    "repe cmpsb",
    "je 3f",
    "movzx eax, byte ptr [rdi - 1]",
    "movzx ecx, byte ptr [rsi - 1]",
    "sub eax, ecx",
    "3:",
    "ret",
);
