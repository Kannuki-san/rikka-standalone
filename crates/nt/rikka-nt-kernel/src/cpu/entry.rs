use std::arch::naked_asm;
use std::mem::offset_of;
use std::ops::Range;
use std::sync::atomic::{AtomicPtr, Ordering};

use rikka_nt_abi::{Context, NtStatus};

use super::block::{BLOCK_LEN, KERNEL, ThreadBlock, USER};

pub(crate) const SERVICE_COUNT: usize = 0x4000;
const _: () = assert!(SERVICE_COUNT.is_power_of_two());
const SHADOW_SPACE: u64 = 0x20;

/// The registers user mode entered the kernel with.
#[derive(Debug)]
#[repr(C, align(16))]
pub struct Frame {
    pub(crate) number: u64,
    pub(super) rbx: u64,
    rbp: u64,
    rsi: u64,
    rdi: u64,
    r12: u64,
    r13: u64,
    r14: u64,
    r15: u64,
    pub(crate) rsp: u64,
    pub(crate) rip: u64,
    registers: [u64; 4],
    pub(super) mxcsr: u32,
    pub(super) is_compat: u32,
    xmm: [[u64; 2]; 10],
}

const IS_WRITTEN: u32 = 2;

pub(crate) type RawEntry = unsafe extern "sysv64" fn(&mut Frame) -> u64;

/// The code that answers one system call.
#[derive(Clone, Copy, Debug)]
pub struct Entry(pub(crate) RawEntry);

pub(super) mod services {
    use super::{AtomicPtr, SERVICE_COUNT, unregistered};

    pub(in crate::cpu) static TABLE: [AtomicPtr<()>; SERVICE_COUNT] =
        [const { AtomicPtr::new(unregistered as *mut ()) }; SERVICE_COUNT];
}

pub(crate) fn register(number: u32, entry: RawEntry) {
    services::TABLE[number as usize].store(entry as *mut (), Ordering::Relaxed);
}

pub(crate) fn entry_address() -> u64 {
    system_call_entry as *const () as u64
}

unsafe extern "sysv64" fn unregistered(frame: &mut Frame) -> u64 {
    tracing::warn!(
        number = format_args!("{:#x}", frame.number),
        "unknown system call"
    );
    NtStatus::INVALID_SYSTEM_SERVICE.0.into()
}

pub(crate) fn current_frame() -> Option<&'static Frame> {
    let frame: *const Frame;
    unsafe {
        std::arch::asm!(
            "mov {}, gs:[{}]",
            out(reg) frame,
            const block_field(offset_of!(ThreadBlock, frame)),
            options(nostack, readonly, preserves_flags),
        );
        frame.as_ref()
    }
}

const _: () = assert!(offset_of!(Frame, xmm) % 16 == 0);

impl Frame {
    pub(super) fn write_to(&self, context: &mut Context) {
        context.rbx = self.rbx;
        context.rbp = self.rbp;
        context.rsi = self.rsi;
        context.rdi = self.rdi;
        context.r12 = self.r12;
        context.r13 = self.r13;
        context.r14 = self.r14;
        context.r15 = self.r15;
        context.mxcsr = self.mxcsr;
        context.floating.mxcsr = self.mxcsr;
        context.floating.xmm[6..16].copy_from_slice(&self.xmm);
    }

    pub(super) fn written(number: u32, arguments: u64) -> Self {
        Self {
            number: number.into(),
            rbx: 0,
            rbp: 0,
            rsi: 0,
            rdi: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            rsp: arguments,
            rip: 0,
            registers: [0; 4],
            mxcsr: 0,
            is_compat: IS_WRITTEN,
            xmm: [[0; 2]; 10],
        }
    }

    pub(crate) fn is_compat(&self) -> bool {
        self.is_compat != 0
    }

    pub(crate) fn drop_arguments(&mut self, count: usize) {
        if self.is_compat() {
            self.rsp += (count * size_of::<u32>()) as u64;
        }
    }

    pub(super) fn registers(&self) -> &[u64; 4] {
        &self.registers
    }

    pub(super) fn stack_arguments(&self) -> *const u64 {
        (self.rsp + SHADOW_SPACE) as *const u64
    }

    pub(crate) fn argument(&self, index: usize) -> Result<u64, NtStatus> {
        if self.is_compat == IS_WRITTEN {
            return Ok(unsafe { (self.rsp as *const u64).add(index).read() });
        }
        if self.is_compat() {
            let at = super::User::<u32>::new(self.rsp).at(index);
            return at.read().map(u64::from);
        }
        match self.registers.get(index) {
            Some(&value) => Ok(value),
            None => {
                let at = self.rsp + SHADOW_SPACE + 8 * (index - self.registers.len()) as u64;
                super::User::<u64>::new(at).read()
            }
        }
    }
}

#[unsafe(naked)]
unsafe extern "C" fn system_call_entry() {
    naked_asm!(
        "mov r11, rsp",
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
        "mov [rsp + {registers}], r10",
        "mov [rsp + {registers} + 0x08], rdx",
        "mov [rsp + {registers} + 0x10], r8",
        "mov [rsp + {registers} + 0x18], r9",
        "mov rcx, [r11]",
        "add r11, 8",
        "mov [rsp + {rip}], rcx",
        "mov [rsp + {rsp}], r11",
        "mov dword ptr [rsp + {is_compat}], 0",
        "stmxcsr [rsp + {mxcsr}]",
        "movaps [rsp + {xmm}], xmm6",
        "movaps [rsp + {xmm} + 0x10], xmm7",
        "movaps [rsp + {xmm} + 0x20], xmm8",
        "movaps [rsp + {xmm} + 0x30], xmm9",
        "movaps [rsp + {xmm} + 0x40], xmm10",
        "movaps [rsp + {xmm} + 0x50], xmm11",
        "movaps [rsp + {xmm} + 0x60], xmm12",
        "movaps [rsp + {xmm} + 0x70], xmm13",
        "movaps [rsp + {xmm} + 0x80], xmm14",
        "movaps [rsp + {xmm} + 0x90], xmm15",
        "mov gs:[{frame}], rsp",
        "cmp qword ptr gs:[{user_base}], 0",
        "jne 5f",
        "6:",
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
        "movaps xmm6, [rsp + {xmm}]",
        "movaps xmm7, [rsp + {xmm} + 0x10]",
        "movaps xmm8, [rsp + {xmm} + 0x20]",
        "movaps xmm9, [rsp + {xmm} + 0x30]",
        "movaps xmm10, [rsp + {xmm} + 0x40]",
        "movaps xmm11, [rsp + {xmm} + 0x50]",
        "movaps xmm12, [rsp + {xmm} + 0x60]",
        "movaps xmm13, [rsp + {xmm} + 0x70]",
        "movaps xmm14, [rsp + {xmm} + 0x80]",
        "movaps xmm15, [rsp + {xmm} + 0x90]",
        "mov r11, gs:[{user_base}]",
        "test r11, r11",
        "jnz 7f",
        "8:",
        "mov byte ptr gs:[{selector}], {user}",
        ".globl rikka_nt_leaving",
        ".hidden rikka_nt_leaving",
        "rikka_nt_leaving:",
        "mov r11, gs:[{requests}]",
        "cmp dword ptr [r11], 0",
        "jne 4f",
        "mov r11, [rsp + {rsp}]",
        "lea rsp, [r11 - 8]",
        "ret",
        ".globl rikka_nt_left",
        ".hidden rikka_nt_left",
        "rikka_nt_left:",
        "4:",
        "mov byte ptr gs:[{selector}], {kernel}",
        "cmp qword ptr gs:[{user_base}], 0",
        "je 9f",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "9:",
        "mov rdi, rsp",
        "mov rsi, rax",
        "call {attend}",
        "jmp 3b",
        "5:",
        "mov rcx, gs:[{kernel_base}]",
        "wrfsbase rcx",
        "jmp 6b",
        "7:",
        "wrfsbase r11",
        "jmp 8b",
        user_base = const block_field(offset_of!(ThreadBlock, user_base)),
        kernel_base = const block_field(offset_of!(ThreadBlock, kernel_base)),
        kernel_stack = const block_field(offset_of!(ThreadBlock, kernel_stack)),
        selector = const block_field(offset_of!(ThreadBlock, selector)),
        frame = const block_field(offset_of!(ThreadBlock, frame)),
        kernel = const KERNEL,
        user = const USER,
        frame_len = const size_of::<Frame>(),
        number = const offset_of!(Frame, number),
        rbx = const offset_of!(Frame, rbx),
        rsp = const offset_of!(Frame, rsp),
        rip = const offset_of!(Frame, rip),
        registers = const offset_of!(Frame, registers),
        mxcsr = const offset_of!(Frame, mxcsr),
        is_compat = const offset_of!(Frame, is_compat),
        xmm = const offset_of!(Frame, xmm),
        number_mask = const SERVICE_COUNT - 1,
        services = sym services::TABLE,
        requests = const block_field(offset_of!(ThreadBlock, requests)),
        attend = sym super::interrupt::attend,
    )
}

unsafe extern "C" {
    static rikka_nt_leaving: u8;
    static rikka_nt_left: u8;
}

pub(super) fn leaving_range() -> Range<u64> {
    &raw const rikka_nt_leaving as u64..look_again()
}

pub(super) fn look_again() -> u64 {
    &raw const rikka_nt_left as u64
}

pub(super) const fn block_field(offset: usize) -> i32 {
    offset as i32 - BLOCK_LEN as i32
}
