use std::io;
use std::mem::offset_of;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_nt_abi::{Context, ExceptionRecord, FloatingState, NtStatus, context_flags};

use super::block::{KERNEL, ThreadBlock, USER, has_block};
use super::entry::{Frame, block_field, enter_by_instruction};
use super::user::landing_for;
use super::vectors::{self, Vectors};
use super::{breakpoints, entry_address, instrumentation, resume};
use crate::cpu::User;
use crate::debugging;
use crate::memory::{Access, Outcome};
use crate::process::Process;
use crate::session::Session;

const RECORD_AT: u64 = 0x4f0;
const MACHINE_FRAME_AT: u64 = 0x590;
const EXCEPTION_FRAME_LEN: u64 = 0x5c0;

const PAGE_FAULT_VECTOR: i64 = 14;
const WRITE_FAULT: i64 = 1 << 1;
const FETCH_FAULT: i64 = 1 << 4;
const BREAKPOINT_LEN: u64 = 1;
const TRAP_FLAG: i64 = Context::TRAP_FLAG as i64;
pub(super) const STATUS_REGISTER: usize = 4;
pub(super) const STEPPED: u64 = 1 << 14;
const INTERRUPT_LEN: u64 = 2;
const FPE_INTDIV: i32 = 1;

pub(crate) fn install() -> io::Result<()> {
    for signal in [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGTRAP,
        libc::SIGSYS,
    ] {
        super::direct::handle_signal(signal, super::handler::on_fault)?;
    }
    super::direct::handle_signal(super::interrupt::INTERRUPT, super::handler::on_request)?;
    Ok(())
}

pub(super) fn in_kernel() -> bool {
    if !has_block() {
        return true;
    }
    let selector: u8;
    unsafe {
        std::arch::asm!(
            "mov {}, gs:[{}]",
            out(reg_byte) selector,
            const block_field(offset_of!(ThreadBlock, selector)),
            options(nostack, readonly, preserves_flags),
        );
    }
    selector == KERNEL
}

pub(super) struct InKernel;

impl InKernel {
    pub(super) fn enter() -> Self {
        unsafe {
            std::arch::asm!(
                "mov byte ptr gs:[{}], {}",
                const block_field(offset_of!(ThreadBlock, selector)),
                const KERNEL,
                options(nostack, preserves_flags),
            );
        }
        Self
    }
}

impl Drop for InKernel {
    fn drop(&mut self) {
        unsafe {
            std::arch::asm!(
                "mov byte ptr gs:[{}], {}",
                const block_field(offset_of!(ThreadBlock, selector)),
                const USER,
                options(nostack, preserves_flags),
            );
        }
    }
}

fn enter_kernel(machine: &mut libc::mcontext_t, behind: u64) {
    let mut context = read_context(machine);
    context.rip = behind;
    std::mem::forget(InKernel::enter());
    let frame = super::interrupt::place_frame(Frame::of_instruction(&context));
    let entry = enter_by_instruction as *const () as u64;
    machine.gregs[libc::REG_RSP as usize] = frame as i64;
    machine.gregs[libc::REG_RIP as usize] = entry as i64;
    machine.gregs[libc::REG_EFL as usize] = Context::INITIAL_EFLAGS.into();
}

enum Protection {
    FastFail,
    DebugService,
    SystemCall,
    Privileged,
    Other,
}

fn protection_cause(rip: u64) -> Protection {
    match User::<[u8; 2]>::new(rip).read() {
        Ok([0xcd, 0x29]) => Protection::FastFail,
        Ok([0xcd, 0x2d]) => Protection::DebugService,
        Ok([0xcd, 0x2e]) => Protection::SystemCall,
        Ok([0xf4 | 0xfa | 0xfb | 0xe4..=0xe7 | 0xec..=0xef, _]) => Protection::Privileged,
        Ok([0x0f, 0x20..=0x23 | 0x30 | 0x32]) => Protection::Privileged,
        _ => Protection::Other,
    }
}

enum Stop {
    Breakpoint,
    Stepped,
    Watched(u64),
}

unsafe fn stop_cause(info: *const libc::siginfo_t) -> Stop {
    const FROM_KERNEL: i32 = 0x80;
    const TRAP_PERF: i32 = 6;
    const DATA_AT: usize = 24;
    match unsafe { (*info).si_code } {
        FROM_KERNEL => Stop::Breakpoint,
        TRAP_PERF => Stop::Watched(unsafe { info.byte_add(DATA_AT).cast::<u64>().read() }),
        _ => Stop::Stepped,
    }
}

pub(super) fn is_kernel_code(address: u64) -> bool {
    unsafe extern "C" {
        static __executable_start: u8;
        static etext: u8;
    }
    (&raw const __executable_start as u64..&raw const etext as u64).contains(&address)
}

fn step_over(machine: &mut libc::mcontext_t, stop: &Stop, rip: u64) -> bool {
    let code = machine.gregs[libc::REG_CSGSFS as usize] as u16;
    let is_translation = code == Context::CODE_SELECTOR
        && Process::known().is_some_and(|process| process.narrow.is_some());
    match stop {
        Stop::Watched(_) if in_kernel() => true,
        Stop::Stepped if in_kernel() || is_kernel_code(rip) => {
            machine.gregs[libc::REG_EFL as usize] &= !TRAP_FLAG;
            super::interrupt::step_later();
            true
        }
        Stop::Stepped if is_translation => {
            let _in_kernel = InKernel::enter();
            machine.gregs[libc::REG_EFL as usize] &= !TRAP_FLAG;
            let stack = User::<u32>::new(machine.gregs[libc::REG_RSP as usize] as u64);
            if let Ok(back) = stack.read() {
                breakpoints::stop_at(back.into());
            }
            true
        }
        _ => false,
    }
}

fn place_of(address: u64) -> String {
    let mut found: libc::Dl_info = unsafe { std::mem::zeroed() };
    if unsafe { libc::dladdr(address as *const _, &raw mut found) } == 0 {
        return format!("{address:#x}");
    }
    let name = unsafe { std::ffi::CStr::from_ptr(found.dli_fname) }.to_string_lossy();
    format!("{name}+{:#x}", address - found.dli_fbase as u64)
}

fn callers_at(stack: u64) -> String {
    const WORDS: usize = 1024;
    const MOST: usize = 40;
    let words = (0..WORDS).map_while(|index| User::<u64>::new(stack).at(index).read().ok());
    let callers = words.filter(|word| is_kernel_code(*word)).map(place_of);
    callers.take(MOST).collect::<Vec<_>>().join(" ")
}

pub(super) unsafe extern "C" fn on_fault(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    let machine = unsafe { &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext };
    let rip = machine.gregs[libc::REG_RIP as usize] as u64;

    if signal == libc::SIGSYS {
        return enter_kernel(machine, rip);
    }

    let address = unsafe { (*info).si_addr() } as u64;
    let error = machine.gregs[libc::REG_ERR as usize];
    let is_page_fault = machine.gregs[libc::REG_TRAPNO as usize] == PAGE_FAULT_VECTOR;
    let access = if error & FETCH_FAULT != 0 {
        Access::Execute
    } else if error & WRITE_FAULT != 0 {
        Access::Write
    } else {
        Access::Read
    };

    let stop = (signal == libc::SIGTRAP).then(|| unsafe { stop_cause(info) });
    if let Some(stop) = &stop
        && step_over(machine, stop, rip)
    {
        return;
    }
    if let Some(landing) = landing_for(rip) {
        let resolved = is_page_fault
            && Process::known().is_some_and(|process| {
                process.memory.fault(address as usize, access) == Outcome::Resolved
            });
        if !resolved {
            machine.gregs[libc::REG_RIP as usize] = landing as i64;
        }
        return;
    }
    if in_kernel() {
        static IS_TOLD: AtomicBool = AtomicBool::new(false);
        let is_first = !IS_TOLD.swap(true, Ordering::AcqRel);
        if is_first {
            tracing::error!(
                signal,
                rip = place_of(rip),
                entry = place_of(entry_address()),
                address = format_args!("{address:#x}"),
                rsp = format_args!("{:#x}", machine.gregs[libc::REG_RSP as usize]),
                callers = callers_at(machine.gregs[libc::REG_RSP as usize] as u64),
                "fault in kernel"
            );
        }
        unsafe { libc::signal(signal, libc::SIG_DFL) };
        return;
    }

    let _in_kernel = InKernel::enter();
    let mut record = ExceptionRecord {
        address: rip,
        ..ExceptionRecord::default()
    };
    let mut debug_status = 0;
    match signal {
        libc::SIGBUS => {
            record.code = NtStatus::IN_PAGE_ERROR.0;
            record.parameter_count = 3;
            record.parameters[0] = access.code();
            record.parameters[1] = address;
            record.parameters[2] = NtStatus::END_OF_FILE.0.into();
        }
        libc::SIGSEGV if is_page_fault => {
            let status = match Process::current().memory.fault(address as usize, access) {
                Outcome::Resolved => return,
                Outcome::Guard => NtStatus::GUARD_PAGE_VIOLATION,
                Outcome::StackOverflow => NtStatus::STACK_OVERFLOW,
                Outcome::Violation => NtStatus::ACCESS_VIOLATION,
            };
            record.code = status.0;
            record.parameter_count = 2;
            record.parameters[0] = access.code();
            record.parameters[1] = address;
        }
        libc::SIGSEGV => match protection_cause(rip) {
            Protection::FastFail => {
                let code = machine.gregs[libc::REG_RCX as usize];
                tracing::error!(code, rip = format_args!("{rip:#x}"), "program failed fast");
                record.code = NtStatus::STACK_BUFFER_OVERRUN.0;
                trace_exception(&record, &read_context(machine));
                Process::current().exit(NtStatus::STACK_BUFFER_OVERRUN);
            }
            Protection::DebugService => {
                const PRINT: u64 = 1;
                const LOAD_SYMBOLS: u64 = 3;
                const COMMAND: u64 = 5;
                let service = machine.gregs[libc::REG_RAX as usize] as u64;
                let behind = rip + INTERRUPT_LEN + BREAKPOINT_LEN;
                machine.gregs[libc::REG_RIP as usize] = behind as i64;
                if matches!(service, PRINT | LOAD_SYMBOLS..=COMMAND) {
                    return;
                }
                record.code = NtStatus::BREAKPOINT.0;
                record.address = behind;
                record.parameter_count = 1;
                record.parameters[0] = service;
            }
            Protection::SystemCall => return enter_kernel(machine, rip + INTERRUPT_LEN),
            Protection::Privileged => record.code = NtStatus::PRIVILEGED_INSTRUCTION.0,
            Protection::Other => {
                record.code = NtStatus::ACCESS_VIOLATION.0;
                record.parameter_count = 2;
                record.parameters[1] = u64::MAX;
            }
        },
        libc::SIGILL => record.code = NtStatus::ILLEGAL_INSTRUCTION.0,
        libc::SIGFPE => record.code = floating_status(unsafe { (*info).si_code }).0,
        _ => match stop {
            Some(Stop::Breakpoint) | None => {
                record.code = NtStatus::BREAKPOINT.0;
                record.address = rip - BREAKPOINT_LEN;
                record.parameter_count = 1;
            }
            Some(Stop::Stepped | Stop::Watched(breakpoints::ON_RETURN)) => {
                breakpoints::forget_stop();
                machine.gregs[libc::REG_EFL as usize] &= !TRAP_FLAG;
                record.code = NtStatus::SINGLE_STEP.0;
                debug_status = STEPPED | breakpoints::hits();
            }
            Some(Stop::Watched(index)) => {
                record.code = NtStatus::SINGLE_STEP.0;
                debug_status = 1 << index | breakpoints::hits();
            }
        },
    }

    trace_mapping(address);
    let mut interrupted = read_context(machine);
    interrupted.debug[STATUS_REGISTER] = debug_status;
    trace_exception(&record, &interrupted);
    raise(record, &mut interrupted, Vectors::of(machine).as_ref());
    write_whole_context(machine, &interrupted);
}

pub(super) fn raise(mut record: ExceptionRecord, context: &mut Context, vectors: Option<&Vectors>) {
    super::interrupt::thread().add_debug(context);
    if context.cs == Context::NARROW_CODE_SELECTOR {
        record.code = match NtStatus(record.code) {
            NtStatus::BREAKPOINT => NtStatus::WX86_BREAKPOINT.0,
            NtStatus::SINGLE_STEP => NtStatus::WX86_SINGLE_STEP.0,
            _ => record.code,
        };
    }
    let mut offered = *context;
    if debugging::tell_exception(&record, &mut offered, true) {
        *context = offered;
        return;
    }
    let is_breakpoint = matches!(
        NtStatus(record.code),
        NtStatus::BREAKPOINT | NtStatus::WX86_BREAKPOINT
    );
    if is_breakpoint {
        context.rip -= BREAKPOINT_LEN;
    }
    if let Err(status) = push_exception(&record, context, vectors) {
        if debugging::tell_exception(&record, &mut offered, false) {
            *context = offered;
            return;
        }
        tracing::error!(%status, ?record, "failed to deliver exception");
        Process::current().exit(NtStatus(record.code));
    }
}

fn trace_mapping(address: u64) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let start = |line: &str| {
        let (start, _) = line.split_once('-')?;
        u64::from_str_radix(start, 16).ok()
    };
    let after = maps
        .lines()
        .take_while(|line| start(line).is_some_and(|start| start <= address));
    let around = after.collect::<Vec<_>>();
    for line in around.iter().rev().take(3) {
        tracing::debug!(line, "mapping");
    }
}

fn floating_status(code: i32) -> NtStatus {
    match code {
        FPE_INTDIV => NtStatus::INTEGER_DIVIDE_BY_ZERO,
        _ => NtStatus(0xc000_02b5),
    }
}

pub(super) fn read_context(machine: &libc::mcontext_t) -> Context {
    let register = |index: libc::c_int| machine.gregs[index as usize] as u64;
    let mut context = Context::starting_at(register(libc::REG_RIP), register(libc::REG_RSP));
    context.flags = context_flags::ALL;
    context.cs = register(libc::REG_CSGSFS) as u16;
    context.eflags = register(libc::REG_EFL) as u32;
    context.rax = register(libc::REG_RAX);
    context.rcx = register(libc::REG_RCX);
    context.rdx = register(libc::REG_RDX);
    context.rbx = register(libc::REG_RBX);
    context.rbp = register(libc::REG_RBP);
    context.rsi = register(libc::REG_RSI);
    context.rdi = register(libc::REG_RDI);
    context.r8 = register(libc::REG_R8);
    context.r9 = register(libc::REG_R9);
    context.r10 = register(libc::REG_R10);
    context.r11 = register(libc::REG_R11);
    context.r12 = register(libc::REG_R12);
    context.r13 = register(libc::REG_R13);
    context.r14 = register(libc::REG_R14);
    context.r15 = register(libc::REG_R15);
    context.floating = unsafe { machine.fpregs.cast::<FloatingState>().read_unaligned() };
    context.mxcsr = context.floating.mxcsr;
    context
}

pub(super) fn write_whole_context(machine: &mut libc::mcontext_t, context: &Context) {
    write_context(machine, context);
    let registers = [
        (libc::REG_EFL, context.eflags.into()),
        (libc::REG_RAX, context.rax),
        (libc::REG_RBX, context.rbx),
        (libc::REG_RBP, context.rbp),
        (libc::REG_RSI, context.rsi),
        (libc::REG_RDI, context.rdi),
        (libc::REG_R8, context.r8),
        (libc::REG_R9, context.r9),
        (libc::REG_R10, context.r10),
        (libc::REG_R11, context.r11),
        (libc::REG_R12, context.r12),
        (libc::REG_R13, context.r13),
        (libc::REG_R14, context.r14),
        (libc::REG_R15, context.r15),
    ];
    for (register, value) in registers {
        machine.gregs[register as usize] = value as i64;
    }
    let mut floating = context.floating;
    floating.mxcsr = context.mxcsr;
    unsafe {
        machine
            .fpregs
            .cast::<FloatingState>()
            .write_unaligned(floating)
    };
}

fn write_context(machine: &mut libc::mcontext_t, context: &Context) {
    machine.gregs[libc::REG_RIP as usize] = context.rip as i64;
    machine.gregs[libc::REG_RSP as usize] = context.rsp as i64;
    machine.gregs[libc::REG_RCX as usize] = context.rcx as i64;
    machine.gregs[libc::REG_RDX as usize] = context.rdx as i64;
    let selector = if context.cs == Context::NARROW_CODE_SELECTOR {
        Context::NARROW_CODE_SELECTOR
    } else {
        Context::CODE_SELECTOR
    };
    let selectors = &mut machine.gregs[libc::REG_CSGSFS as usize];
    *selectors = *selectors & !0xffff | i64::from(selector);
}

fn push_exception(
    record: &ExceptionRecord,
    context: &mut Context,
    vectors: Option<&Vectors>,
) -> Result<(), NtStatus> {
    let rsp = vectors::push(context, vectors, EXCEPTION_FRAME_LEN)?;
    User::new(rsp + RECORD_AT).write(*record)?;
    let machine_frame = [
        context.rip,
        u64::from(context.cs),
        u64::from(context.eflags),
        context.rsp,
        u64::from(context.ss),
    ];
    User::new(rsp + MACHINE_FRAME_AT).write(machine_frame)?;
    context.rsp = rsp;
    context.cs = Context::CODE_SELECTOR;
    instrumentation::enter(context, Session::current().dispatchers.exception);
    Ok(())
}

pub(crate) fn dispatch_exception(
    record: &ExceptionRecord,
    mut context: Context,
    vectors: Option<&Vectors>,
) -> NtStatus {
    if debugging::tell_exception(record, &mut context, true) {
        unsafe { resume(&context, vectors) }
    }
    match push_exception(record, &mut context, vectors) {
        Ok(()) => unsafe { resume(&context, None) },
        Err(status) => status,
    }
}

pub(crate) fn trace_exception(record: &ExceptionRecord, context: &Context) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    trace_registers(record, context);
    if let Some(caller) = crate::narrow::translated_caller(context) {
        trace_registers(record, &caller);
    }
}

fn trace_registers(record: &ExceptionRecord, context: &Context) {
    const WORDS: usize = 8192;
    let joined = |words: &mut dyn Iterator<Item = u64>| {
        let words = words.map(|word| format!("{word:x}"));
        words.collect::<Vec<_>>().join(" ")
    };
    let Context { rsp, r8, r9, .. } = *context;
    let registers = [
        r8,
        r9,
        context.r10,
        context.r11,
        context.r12,
        context.r13,
        context.r14,
        context.r15,
        context.rdi,
        context.rsi,
        context.rbp,
        context.rbx,
        context.rdx,
        context.rax,
        context.rcx,
        rsp,
    ];
    let registers = joined(&mut registers.into_iter());
    let mut stack = (0..WORDS).map_while(|index| User::<u64>::new(rsp).at(index).read().ok());
    let stack = joined(&mut stack);
    tracing::debug!(
        code = %NtStatus(record.code),
        rip = format_args!("{:#x}", context.rip),
        rsp = format_args!("{rsp:#x}"),
        address = format_args!("{:#x}", record.parameters[1]),
        registers,
        stack,
        "exception"
    );
}
