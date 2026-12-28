use std::mem::MaybeUninit;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_android_cpu::{HostFunction, call_guest, guest_pointer, guest_symbol, signal_found_host};
use rikka_arm64::{Cpu, Flags, HostState};

use crate::loader;
use crate::memory;
use crate::thread::{Activity, Thread, current, number};

const SIGNALS: usize = 65;
const MASK_LEN: u64 = 8;
const DEFAULT: u64 = libc::SIG_DFL as u64;
const IGNORED: u64 = libc::SIG_IGN as u64;
const INVALID: u64 = -(libc::EINVAL as i64) as u64;
const INFORMATION_LEN: usize = size_of::<libc::siginfo_t>();

/// What a program wants done for a signal, the way the kernel is told.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Action {
    handler: u64,
    flags: u64,
    restorer: u64,
    mask: u64,
}

/// The actions of programs for ARM64, which signal handlers read.
struct Known {
    handler: AtomicU64,
    flags: AtomicU64,
    mask: AtomicU64,
}

static ACTIONS: [Known; SIGNALS] = [const {
    Known {
        handler: AtomicU64::new(DEFAULT),
        flags: AtomicU64::new(0),
        mask: AtomicU64::new(0),
    }
}; SIGNALS];

impl Known {
    fn get(&self) -> Action {
        Action {
            handler: self.handler.load(Ordering::Acquire),
            flags: self.flags.load(Ordering::Relaxed),
            restorer: 0,
            mask: self.mask.load(Ordering::Relaxed),
        }
    }

    fn set(&self, action: Action) {
        self.flags.store(action.flags, Ordering::Relaxed);
        self.mask.store(action.mask, Ordering::Relaxed);
        self.handler.store(action.handler, Ordering::Release);
    }
}

/// Signals that came while nothing could be done for them.
#[derive(Default)]
pub(crate) struct Pending {
    signals: AtomicU64,
    information: Option<Box<[MaybeUninit<libc::siginfo_t>; SIGNALS]>>,
}

/// The stack a thread wants its handlers to use.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct AlternateStack {
    start: u64,
    flags: i32,
    len: u64,
}

impl Default for AlternateStack {
    fn default() -> Self {
        Self {
            start: 0,
            flags: libc::SS_DISABLE,
            len: 0,
        }
    }
}

/// Where the state of the processor lies in what the kernel hands to handlers.
mod place {
    pub(super) const MASK: u64 = 40;
    pub(super) const STACK: u64 = 16;
    pub(super) const FAULT: u64 = 176;
    pub(super) const REGISTERS: u64 = 184;
    pub(super) const STACK_POINTER: u64 = REGISTERS + 31 * 8;
    pub(super) const PC: u64 = STACK_POINTER + 8;
    pub(super) const FLAGS: u64 = PC + 8;
    pub(super) const VECTOR_HEADER: u64 = 464;
    pub(super) const VECTORS: u64 = VECTOR_HEADER + 16;
    pub(super) const VECTORS_END: u64 = VECTORS + 32 * 16;
    pub(super) const LEN: u64 = VECTOR_HEADER + 4096;
}

const VECTOR_HEADER: [u32; 2] = [0x4650_8001, 528];

pub(crate) fn mask() -> u64 {
    let mut mask = 0_u64;
    let place = &raw mut mask as u64;
    unsafe { memory::call(libc::SYS_rt_sigprocmask, [0, 0, place, MASK_LEN, 0, 0]) };
    mask
}

pub(crate) fn set_mask(mask: u64) {
    let how = libc::SIG_SETMASK as u64;
    let place = &raw const mask as u64;
    unsafe { memory::call(libc::SYS_rt_sigprocmask, [how, place, 0, MASK_LEN, 0, 0]) };
}

pub(crate) unsafe fn set_alternate_stack(thread: &mut Thread, new: u64, old: u64) -> u64 {
    unsafe {
        if old != 0 {
            (old as *mut AlternateStack).write(thread.alternate_stack);
        }
        if new != 0 {
            thread.alternate_stack = (new as *const AlternateStack).read();
        }
    }
    0
}

/// Remembers what a program wants done for a signal, and has the machine tell
/// us when one comes. While the dynamic linker begins it only looks after
/// crashes, which the machine's own does already.
pub(crate) unsafe fn set_action(signal: u64, new: u64, old: u64) -> u64 {
    let Some(known) = ACTIONS.get(signal as usize).filter(|_| signal != 0) else {
        return INVALID;
    };
    let before = known.get();
    if new != 0 && loader::is_ready() {
        let action = unsafe { (new as *const Action).read() };
        known.set(action);
        if !ask_machine(signal as i32, action) {
            known.set(before);
            return INVALID;
        }
    }
    if old != 0 {
        unsafe { (old as *mut Action).write(before) };
    }
    0
}

/// Sets the action of the machine's C library, or of the runtime, which hands
/// on what it does not want itself.
fn ask_machine(signal: i32, action: Action) -> bool {
    #[repr(C)]
    struct MachineAction {
        flags: i32,
        handler: u64,
        mask: u64,
        restorer: u64,
    }
    static HANDLER: AtomicU64 = AtomicU64::new(0);
    let handler = match action.handler {
        DEFAULT | IGNORED => action.handler,
        _ => {
            if HANDLER.load(Ordering::Acquire) == 0 {
                let pointer = guest_pointer(HostFunction::new(on_signal as *const (), 0));
                HANDLER.store(pointer.unwrap_or(IGNORED), Ordering::Release);
            }
            HANDLER.load(Ordering::Acquire)
        }
    };
    const KEPT: i32 = libc::SA_RESTART | libc::SA_NODEFER | libc::SA_NOCLDSTOP | libc::SA_NOCLDWAIT;
    let wanted = MachineAction {
        flags: action.flags as i32 & KEPT | libc::SA_SIGINFO | libc::SA_ONSTACK,
        handler,
        mask: action.mask,
        restorer: 0,
    };
    let set = guest_symbol("/libsigchain.so", "sigaction")
        .or_else(|| guest_symbol("/bionic/libc.so", "sigaction"));
    let arguments = [signal as u64, &raw const wanted as u64, 0, 0, 0, 0];
    set.is_some_and(|set| unsafe { call_guest(set, arguments) } == 0)
}

const fn is_fault(signal: i32) -> bool {
    matches!(
        signal,
        libc::SIGSEGV | libc::SIGBUS | libc::SIGFPE | libc::SIGILL | libc::SIGTRAP
    )
}

/// Answers a signal of the machine that a program for ARM64 wants.
extern "C" fn on_signal(
    signal: i32,
    information: *const libc::siginfo_t,
    context: *mut libc::ucontext_t,
) {
    let Some(thread) = current() else {
        return;
    };
    let is_own_fault = is_fault(signal) && unsafe { (*information).si_code } > 0;
    let is_possible = match thread.activity() {
        Activity::Waiting => true,
        Activity::Outside => !signal_found_host(),
        Activity::Inside => false,
    };
    if is_own_fault && thread.activity() == Activity::Inside {
        unsafe { answer_fault(thread, signal, information, &mut (*context).uc_mcontext) };
        return;
    }
    if is_possible || is_own_fault {
        unsafe { answer(thread, signal, information) };
        return;
    }
    let pending = &mut thread.pending;
    let kept = pending
        .information
        .get_or_insert_with(|| Box::new([MaybeUninit::uninit(); SIGNALS]));
    unsafe { ptr::copy_nonoverlapping(information, kept[signal as usize].as_mut_ptr(), 1) };
    pending.signals.fetch_or(1 << signal, Ordering::Release);
    thread.context.interrupt();
}

/// Answers a fault of an instruction, which goes on with the state the handler
/// leaves.
unsafe fn answer_fault(
    thread: &mut Thread,
    signal: i32,
    information: *const libc::siginfo_t,
    machine: &mut libc::mcontext_t,
) {
    const ORDER: [i32; 16] = [
        libc::REG_RAX,
        libc::REG_RCX,
        libc::REG_RDX,
        libc::REG_RBX,
        libc::REG_RSP,
        libc::REG_RBP,
        libc::REG_RSI,
        libc::REG_RDI,
        libc::REG_R8,
        libc::REG_R9,
        libc::REG_R10,
        libc::REG_R11,
        libc::REG_R12,
        libc::REG_R13,
        libc::REG_R14,
        libc::REG_R15,
    ];
    let registers = &mut machine.gregs;
    let vectors = unsafe { (*machine.fpregs)._xmm };
    let state = HostState {
        pc: registers[libc::REG_RIP as usize] as u64,
        general: ORDER.map(|register| registers[register as usize] as u64),
        vectors: vectors.map(|vector| unsafe { std::mem::transmute(vector.element) }),
        flags: registers[libc::REG_EFL as usize] as u64,
    };
    let (pc, stack) = thread.context.way_out();
    unsafe {
        loader::translator().recover(&mut thread.context, &state);
        answer(thread, signal, information);
    }
    registers[libc::REG_RIP as usize] = pc as i64;
    registers[libc::REG_RSP as usize] = stack as i64;
}

/// Answers the signals that came while that could not be done.
pub(crate) fn answer_pending(thread: &mut Thread) {
    while thread.pending.signals.load(Ordering::Acquire) != 0 {
        let signal = thread.pending.signals.load(Ordering::Acquire).trailing_zeros();
        let bit = 1 << signal;
        let before = mask();
        let action = ACTIONS[signal as usize].get();
        set_mask(before | action.mask | bit >> 1);
        thread.pending.signals.fetch_and(!bit, Ordering::AcqRel);
        let information = thread.pending.information.as_ref();
        let information = information.map(|kept| unsafe { kept[signal as usize].assume_init() });
        if let Some(information) = information {
            unsafe { answer(thread, signal as i32, &information) };
        }
        set_mask(before);
    }
}

/// Answers what an instruction itself has raised.
pub(crate) fn raise(thread: &mut Thread, signal: i32) {
    const BY_KERNEL: i32 = 1;
    if ACTIONS[signal as usize].get().handler > IGNORED {
        let mut information = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
        information.si_signo = signal;
        information.si_code = BY_KERNEL;
        let address = (&raw mut information).cast::<u64>();
        unsafe { address.add(2).write(thread.cpu().pc) };
        unsafe { answer(thread, signal, &information) };
        return;
    }
    let process = u64::from(std::process::id());
    let arguments = [process, number() as u64, signal as u64, 0, 0, 0];
    unsafe {
        memory::call(libc::SYS_tgkill, arguments);
        libc::_exit(128 + signal);
    }
}

/// Runs the handler for a signal on top of what the thread is at.
unsafe fn answer(thread: &mut Thread, signal: i32, information: *const libc::siginfo_t) {
    const ON_ALTERNATE: u64 = libc::SA_ONSTACK as u64;
    const ONCE: u64 = 0x8000_0000;
    let known = &ACTIONS[signal as usize];
    let action = known.get();
    if action.handler <= IGNORED {
        return;
    }
    if action.flags & ONCE != 0 {
        known.set(Action::default());
    }
    let before = thread.cpu().clone();
    let alternate = thread.alternate_stack;
    let mut stack = before.x[Cpu::STACK];
    let range = alternate.start..alternate.start + alternate.len;
    let is_there = alternate.flags & libc::SS_DISABLE == 0;
    if action.flags & ON_ALTERNATE != 0 && is_there && !range.contains(&stack) {
        stack = range.end;
    }
    let context = (stack - place::LEN) & !15;
    let information_at = context - INFORMATION_LEN as u64;
    unsafe {
        ptr::copy_nonoverlapping(information, information_at as *mut libc::siginfo_t, 1);
        write_state(context, &before, alternate, (*information).si_addr() as u64);
    }
    thread.call(
        action.handler,
        |cpu| {
            cpu.x[Cpu::STACK] = information_at;
            cpu.x[0] = signal as u64;
            cpu.x[1] = information_at;
            cpu.x[2] = context;
        },
        |_| {},
    );
    let cpu = thread.cpu();
    *cpu = before;
    unsafe { read_state(context, cpu) };
}

unsafe fn write_state(at: u64, cpu: &Cpu, alternate: AlternateStack, fault: u64) {
    unsafe {
        ptr::write_bytes(at as *mut u8, 0, place::LEN as usize);
        ((at + place::STACK) as *mut AlternateStack).write(alternate);
        ((at + place::MASK) as *mut u64).write(mask());
        ((at + place::FAULT) as *mut u64).write(fault);
        let registers = (at + place::REGISTERS) as *mut u64;
        ptr::copy_nonoverlapping(cpu.x.as_ptr(), registers, cpu.x.len());
        ((at + place::PC) as *mut u64).write(cpu.pc);
        let flags = u64::from(cpu.flags.bits()) << 28;
        ((at + place::FLAGS) as *mut u64).write(flags);
        ((at + place::VECTOR_HEADER) as *mut [u32; 2]).write(VECTOR_HEADER);
        ((at + place::VECTOR_HEADER + 8) as *mut [u32; 2]).write([cpu.fpsr, cpu.fpcr]);
        ((at + place::VECTORS) as *mut [u128; 32]).write_unaligned(cpu.v);
        ((at + place::VECTORS_END) as *mut u64).write(0);
    }
}

/// Takes over what a handler has changed.
unsafe fn read_state(at: u64, cpu: &mut Cpu) {
    unsafe {
        cpu.x = ((at + place::REGISTERS) as *const [u64; 32]).read();
        cpu.pc = ((at + place::PC) as *const u64).read();
        let flags = ((at + place::FLAGS) as *const u64).read();
        cpu.flags = Flags::from_bits((flags >> 28) as u8 & 15);
        cpu.v = ((at + place::VECTORS) as *const [u128; 32]).read_unaligned();
    }
}
