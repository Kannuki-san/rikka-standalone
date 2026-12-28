use std::arch::naked_asm;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::cpu::{Cpu, Exclusive, Flags};
use crate::decode::decode;

/// How far into the registers the code of the host points, so that most of
/// them are close.
pub(crate) const BIAS: i32 = 128;
const CACHE_BITS: u32 = 12;
pub(crate) const CACHE_LEN: usize = 1 << CACHE_BITS;

/// Code of the host for an address of the program.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) address: u64,
    pub(crate) code: u64,
}

/// What a thread runs translated code with.
#[repr(C, align(64))]
#[derive(Debug)]
pub struct Context {
    pub cpu: Cpu,
    pub(crate) leave: u64,
    pub(crate) assist: u64,
    pub(crate) cache: [Entry; CACHE_LEN],
    pub(crate) is_interrupted: AtomicU32,
    /// The stack of the host while translated code runs.
    host_stack: u64,
}

/// Why translated code has come back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Reason {
    /// It does not know where the next instruction is.
    Look,
    /// A jump to one address can be led there for good.
    Link,
    /// The next instruction is one the caller looks after.
    Stop,
}

#[repr(C)]
pub(crate) struct Left {
    pub(crate) reason: u64,
    /// Where the jump is that can be led to its target.
    pub(crate) place: u64,
}

impl Context {
    #[must_use]
    pub fn new() -> Box<Self> {
        let mut context = unsafe { Box::<Self>::new_zeroed().assume_init() };
        context.cpu = Cpu::new();
        context.leave = leave as *const () as u64;
        context.assist = assist as *const () as u64;
        context.cache.fill(Entry {
            address: u64::MAX,
            code: 0,
        });
        context
    }

    /// Has the program stop soon, at a place where all of its state is known.
    /// This is all a signal handler may do to a running context.
    pub fn interrupt(&self) {
        self.is_interrupted.store(1, Ordering::Release);
    }

    pub(crate) fn take_interrupt(&self) -> bool {
        self.is_interrupted.load(Ordering::Relaxed) != 0
            && self.is_interrupted.swap(0, Ordering::Acquire) != 0
    }

    /// Where the host goes on, and with which stack, to leave the program from
    /// wherever a fault has found it. The program then goes on with the state
    /// the context has.
    #[must_use]
    pub fn way_out(&self) -> (u64, u64) {
        (abandon as *const () as u64, self.host_stack)
    }

    pub(crate) fn remember(&mut self, address: u64, code: u64) {
        self.cache[(address >> 2) as usize % CACHE_LEN] = Entry { address, code };
    }

    /// Runs translated code until it does not know how to go on.
    pub(crate) unsafe fn enter(&mut self, code: u64) -> Left {
        let before = self.host_stack;
        let left = unsafe { enter((&raw mut self.cpu).cast(), code) };
        self.host_stack = before;
        left
    }
}

/// Where parts of the context lie from where the host's code points.
pub(crate) mod place {
    use super::{BIAS, Context, Cpu, Exclusive, Flags, offset_of};

    const fn from(offset: usize) -> i32 {
        offset as i32 - BIAS
    }

    pub(crate) const fn x(register: u8) -> i32 {
        from(offset_of!(Cpu, x)) + register as i32 * 8
    }

    pub(crate) const fn v(register: u8) -> i32 {
        from(offset_of!(Cpu, v)) + register as i32 * 16
    }

    pub(crate) const PC: i32 = from(offset_of!(Cpu, pc));
    pub(crate) const FLAGS: i32 = from(offset_of!(Cpu, flags));
    pub(crate) const NEGATIVE: i32 = FLAGS + offset_of!(Flags, negative) as i32;
    pub(crate) const ZERO: i32 = FLAGS + offset_of!(Flags, zero) as i32;
    pub(crate) const CARRY: i32 = FLAGS + offset_of!(Flags, carry) as i32;
    pub(crate) const OVERFLOW: i32 = FLAGS + offset_of!(Flags, overflow) as i32;
    pub(crate) const THREAD: i32 = from(offset_of!(Cpu, thread));
    const EXCLUSIVE: i32 = from(offset_of!(Cpu, exclusive));
    pub(crate) const SEEN_ADDRESS: i32 = EXCLUSIVE + offset_of!(Exclusive, address) as i32;
    pub(crate) const SEEN: i32 = EXCLUSIVE + offset_of!(Exclusive, low) as i32;
    pub(crate) const LEAVE: i32 = from(offset_of!(Context, leave));
    pub(crate) const ASSIST: i32 = from(offset_of!(Context, assist));
    pub(crate) const CACHE: i32 = from(offset_of!(Context, cache));
    pub(crate) const IS_INTERRUPTED: i32 = from(offset_of!(Context, is_interrupted));
}

/// Does what an instruction says for code that has no better way.
unsafe extern "sysv64" fn assist(cpu: *mut Cpu, word: u32, address: u64) {
    unsafe {
        let cpu = &mut *cpu;
        cpu.pc = address;
        cpu.execute(&decode(word));
    }
}

#[unsafe(naked)]
unsafe extern "sysv64" fn enter(cpu: *mut u8, code: u64) -> Left {
    naked_asm!(
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "sub rsp, 8",
        "mov [rdi + {host_stack}], rsp",
        "lea rbp, [rdi + {bias}]",
        "jmp rsi",
        bias = const BIAS,
        host_stack = const offset_of!(Context, host_stack),
    )
}

/// Leaves translated code from anywhere.
#[unsafe(naked)]
unsafe extern "sysv64" fn abandon() {
    naked_asm!(
        "mov eax, {look}",
        "jmp {leave}",
        look = const Reason::Look as u32,
        leave = sym leave,
    )
}

#[unsafe(naked)]
unsafe extern "sysv64" fn leave() {
    naked_asm!(
        "add rsp, 8",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}
