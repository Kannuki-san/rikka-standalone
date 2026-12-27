use std::mem::offset_of;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use rikka_nt_abi::layout::teb;
use rikka_nt_abi::{Context, ExceptionRecord, FloatingState, NtStatus, context_flags};

use super::block::{BLOCK_LEN, ThreadBlock, has_block};
use super::entry::{self, Frame, block_field, current_frame};
use super::faults::{
    InKernel, STATUS_REGISTER, STEPPED, in_kernel, is_kernel_code, raise, read_context,
    trace_exception, write_whole_context,
};
use super::switch::{go_on, leave_guest, resume, resuming_range};
use super::vectors::{self, Vectors};
use super::{User, compat, instrumentation};
use crate::session::Session;
use crate::thread::{Apc, Thread};

pub(crate) const INTERRUPT: libc::c_int = libc::SIGURG;

pub(crate) mod request {
    pub(crate) const SUSPEND: u32 = 1;
    pub(crate) const TERMINATE: u32 = 2;
    pub(crate) const DELIVER: u32 = 4;
    pub(crate) const REPLACE: u32 = 8;
    pub(crate) const STEP: u32 = 16;
    pub(crate) const SPECIAL: u32 = 32;
}

macro_rules! block_word {
    ($field:ident) => {{
        let value: u64;
        unsafe {
            std::arch::asm!(
                "mov {}, gs:[{}]",
                out(reg) value,
                const block_field(offset_of!(ThreadBlock, $field)),
                options(nostack, readonly, preserves_flags),
            );
        }
        value
    }};
}

pub(super) fn thread() -> &'static Thread {
    let thread = block_word!(thread) as *const Thread;
    unsafe { &*thread }
}

fn requests() -> &'static AtomicU32 {
    let requests = block_word!(requests) as *const AtomicU32;
    unsafe { &*requests }
}

fn blocking() -> &'static AtomicU8 {
    let block = block_word!(own) as usize + offset_of!(ThreadBlock, is_blocking);
    unsafe { &*(block as *const AtomicU8) }
}

pub(crate) fn blocked<T>(call: impl FnOnce() -> T) -> T {
    if !has_block() {
        return call();
    }
    let mark = blocking();
    mark.store(1, Ordering::SeqCst);
    if requests().load(Ordering::SeqCst) & request::TERMINATE != 0 {
        unsafe { leave_guest() }
    }
    let made = call();
    mark.store(0, Ordering::SeqCst);
    made
}

fn floating_state() -> FloatingState {
    let mut state = FloatingState::INITIAL;
    unsafe {
        std::arch::asm!(
            "fxsave64 [{}]",
            in(reg) &raw mut state,
            options(nostack, preserves_flags),
        );
    }
    state
}

fn context_of(frame: &Frame, result: u64) -> Context {
    let mut context = Context::starting_at(frame.rip, frame.rsp);
    context.flags = context_flags::FULL | context_flags::SEGMENTS;
    context.rax = result;
    context.floating = floating_state();
    context.floating.xmm[..6].fill([0; 2]);
    frame.write_to(&mut context);
    if frame.is_compat() {
        context.cs = Context::NARROW_CODE_SELECTOR;
    }
    context
}

pub(crate) fn trace_caller(code: NtStatus) {
    let Some(frame) = current_frame() else {
        return;
    };
    let record = ExceptionRecord {
        code: code.0,
        address: frame.rip,
        ..ExceptionRecord::default()
    };
    trace_exception(&record, &context_of(frame, 0));
}

pub(crate) fn own_context() -> Option<Context> {
    let mut context = context_of(current_frame()?, 0);
    context.debug = thread().debug();
    Some(context)
}

pub(crate) fn exposing(during: impl FnOnce()) {
    if !has_block() {
        return during();
    }
    let Some(frame) = current_frame() else {
        return during();
    };
    let mut context = context_of(frame, 0);
    if thread().expose(&mut context, None, during) {
        thread().replace_registers(context);
    }
}

pub(crate) fn raise_to_user(code: NtStatus, dispatcher: u64) -> Result<(), NtStatus> {
    let mut context = own_context().ok_or(code)?;
    let environment = block_word!(own) + BLOCK_LEN as u64;
    User::new(environment + teb::EXCEPTION_CODE as u64).write(code.0)?;
    context.rsp -= size_of::<u64>() as u64;
    User::new(context.rsp).write(context.rip)?;
    instrumentation::enter(&mut context, dispatcher);
    context.rax = code.0.into();
    thread().replace_registers(context);
    Ok(())
}

fn hold(context: &mut Context, vectors: Option<&mut Vectors>) -> bool {
    thread().hold(context, vectors)
}

pub(super) unsafe extern "sysv64" fn attend(frame: &mut Frame, result: u64) -> u64 {
    let requests = requests();
    let asked = requests.load(Ordering::SeqCst);
    if asked & request::TERMINATE != 0 {
        unsafe { leave_guest() }
    }
    if asked & request::SUSPEND != 0 {
        let mut context = context_of(frame, result);
        if hold(&mut context, None) {
            unsafe { resume(&context, None) }
        }
    }
    if asked & (request::DELIVER | request::SPECIAL) != 0 {
        requests.fetch_and(!(request::DELIVER | request::SPECIAL), Ordering::SeqCst);
        let delivery = Delivery {
            tests_alert: asked & request::DELIVER != 0,
        };
        let mut context = context_of(frame, result);
        if delivery.push_next(&mut context, None) {
            unsafe { resume(&context, None) }
        }
    }
    if asked & request::REPLACE != 0
        && let Some(mut context) = thread().take_replacement()
    {
        if context.rip == frame.rip {
            context.rax = result;
        }
        unsafe { resume(&context, None) }
    }
    if asked & request::STEP != 0 {
        requests.fetch_and(!request::STEP, Ordering::SeqCst);
        let mut context = context_of(frame, result);
        step(&mut context);
        unsafe { resume(&context, None) }
    }
    result
}

pub(super) fn step_later() {
    requests().fetch_or(request::STEP, Ordering::SeqCst);
}

pub(super) fn place_frame(frame: Frame) -> u64 {
    let at = block_word!(kernel_stack) - size_of::<Frame>() as u64;
    unsafe {
        (at as *mut Frame).write(frame);
        std::arch::asm!(
            "mov gs:[{}], {}",
            const block_field(offset_of!(ThreadBlock, frame)),
            in(reg) at,
            options(nostack, preserves_flags),
        );
    }
    at
}

pub(super) unsafe extern "sysv64" fn leave_stepped(frame: &mut Frame, result: u64) -> ! {
    let mut context = context_of(frame, result);
    context.eflags &= !Context::TRAP_FLAG;
    step(&mut context);
    unsafe { resume(&context, None) }
}

fn step(context: &mut Context) {
    let record = ExceptionRecord {
        code: NtStatus::SINGLE_STEP.0,
        address: context.rip,
        ..ExceptionRecord::default()
    };
    context.debug[STATUS_REGISTER] = STEPPED;
    trace_exception(&record, context);
    raise(record, context, None);
}

pub(super) unsafe extern "sysv64" fn attend_resuming(context: &mut Context) {
    let asked = requests().load(Ordering::SeqCst);
    if asked & request::TERMINATE != 0 {
        unsafe { leave_guest() }
    }
    if asked & request::SUSPEND != 0 {
        hold(context, None);
    }
    requests().fetch_and(!(request::DELIVER | request::SPECIAL), Ordering::SeqCst);
    if asked & request::SPECIAL != 0 {
        let vectors = block_word!(vectors) as *const Vectors;
        if Delivery::SPECIAL_ONLY.push_next(context, unsafe { vectors.as_ref() }) {
            unsafe { forget_vectors() }
        }
    }
}

unsafe fn forget_vectors() {
    unsafe {
        std::arch::asm!(
            "mov qword ptr gs:[{}], 0",
            const block_field(offset_of!(ThreadBlock, vectors)),
            options(nostack, preserves_flags),
        );
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Delivery {
    pub(crate) tests_alert: bool,
}

impl Delivery {
    pub(crate) const ALL: Self = Self { tests_alert: true };
    pub(crate) const SPECIAL_ONLY: Self = Self { tests_alert: false };

    pub(crate) fn push_next(self, context: &mut Context, vectors: Option<&Vectors>) -> bool {
        thread().next_apc(self.tests_alert).is_some_and(|apc| {
            match self.push(&apc, context, vectors) {
                Ok(()) => true,
                Err(status) => {
                    tracing::warn!(%status, "failed to deliver APC");
                    false
                }
            }
        })
    }

    fn push(
        self,
        apc: &Apc,
        context: &mut Context,
        vectors: Option<&Vectors>,
    ) -> Result<(), NtStatus> {
        const FRAME_LEN: u64 = 0x5d0;
        const CONTINUATION_AT: u64 = 0x4f0;
        const CALLBACK_DATA_AT: u64 = 0x510;
        const MACHINE_FRAME_AT: u64 = 0x530;
        const RESUMES: u32 = 1;
        const TESTS_ALERT: u32 = 1;
        const DELIVERS: u32 = 2;
        let rsp = vectors::push(context, vectors, FRAME_LEN)?;
        let [first, mut second, third] = apc.arguments;
        if apc.takes_context {
            User::new(rsp + CALLBACK_DATA_AT).write([second, rsp, 0, 0])?;
            second = rsp + CALLBACK_DATA_AT;
        }
        User::new(rsp).write([first, second, third, apc.routine])?;
        let flags = DELIVERS | if self.tests_alert { TESTS_ALERT } else { 0 };
        User::new(rsp + CONTINUATION_AT).write([RESUMES, flags, 0, 0, 0, 0])?;
        let machine_frame = [
            context.rip,
            context.cs.into(),
            context.eflags.into(),
            context.rsp,
            context.ss.into(),
        ];
        User::<[u64; 5]>::new(rsp + MACHINE_FRAME_AT).write(machine_frame)?;
        context.rsp = rsp;
        context.cs = Context::CODE_SELECTOR;
        instrumentation::enter(context, Session::current().dispatchers.apc);
        Ok(())
    }
}

pub(crate) fn deliver_apcs() {
    requests().fetch_or(request::DELIVER, Ordering::SeqCst);
}

pub(super) unsafe extern "C" fn on_request(
    _signal: libc::c_int,
    _info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    if !has_block() {
        return;
    }
    let machine = unsafe { &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext };
    let is_blocking = blocking().load(Ordering::SeqCst) != 0;
    if in_kernel() {
        if !is_blocking {
            return;
        }
        let asked = requests().load(Ordering::SeqCst);
        if asked & request::TERMINATE != 0 {
            machine.gregs[libc::REG_RIP as usize] = leave_guest as *const () as i64;
            machine.gregs[libc::REG_RSP as usize] &= !0xf;
        } else if asked & request::SUSPEND != 0
            && !thread().is_holding()
            && let Some(frame) = current_frame()
        {
            let mut context = context_of(frame, 0);
            if hold(&mut context, None) {
                thread().replace_registers(context);
            }
        }
        return;
    }
    let rip = machine.gregs[libc::REG_RIP as usize] as u64;
    let _in_kernel = InKernel::enter();
    let mut ways_out = entry::ways_out().into_iter().chain([compat::way_out()]);
    if let Some((_, back)) = ways_out.find(|(range, _)| range.contains(&rip)) {
        machine.gregs[libc::REG_RIP as usize] = back as i64;
        machine.gregs[libc::REG_RSP as usize] = block_word!(frame) as i64;
        return;
    }
    if resuming_range().contains(&rip) {
        machine.gregs[libc::REG_RIP as usize] = go_on as *const () as i64;
        machine.gregs[libc::REG_RDI as usize] = block_word!(resuming) as i64;
        return;
    }
    let asked = requests().load(Ordering::SeqCst);
    if asked & request::TERMINATE != 0 {
        machine.gregs[libc::REG_RIP as usize] = leave_guest as *const () as i64;
        let selectors = &mut machine.gregs[libc::REG_CSGSFS as usize];
        *selectors = *selectors & !0xffff | i64::from(Context::CODE_SELECTOR);
        std::mem::forget(_in_kernel);
        return;
    }
    if asked & request::SUSPEND != 0 {
        let mut context = read_context(machine);
        let mut vectors = Vectors::of(machine);
        if hold(&mut context, vectors.as_mut()) {
            write_whole_context(machine, &context);
            if let Some(vectors) = &vectors {
                vectors.give_to(machine);
            }
        }
    }
    if is_kernel_code(rip) {
        return;
    }
    let before = requests().fetch_and(!request::SPECIAL, Ordering::SeqCst);
    if before & request::SPECIAL != 0 {
        let mut context = read_context(machine);
        if Delivery::SPECIAL_ONLY.push_next(&mut context, Vectors::of(machine).as_ref()) {
            write_whole_context(machine, &context);
        }
    }
}
