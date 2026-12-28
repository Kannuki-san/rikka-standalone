use std::arch::naked_asm;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};

use crate::gate::{GATE, add_stub};
use crate::thread::{SLOT, Thread, attach};

const CLOSURE_GATE: u32 = GATE + 16;

/// What a function finds in registers and on the stack, whatever its kind.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// The whole arguments, the first two of which make room for results.
    pub whole: [u64; 6],
    /// Where the arguments behind those lie.
    pub stack: u64,
    /// The register functions do not get arguments in, which a caller that
    /// knows more may use.
    pub extra: u64,
    /// The arguments with a point, the first two of which make room for results.
    pub vectors: [u128; 8],
}

/// Answers a call of the program that goes to a closure.
pub type Closure = Box<dyn Fn(&mut Frame) + Send + Sync>;

static CLOSURES: RwLock<Vec<&'static Closure>> = RwLock::new(Vec::new());

/// Makes a closure callable by its address, and returns that. Such closures
/// stay forever.
pub fn closure_pointer(closure: Closure) -> Option<u64> {
    static ADDING: Mutex<()> = Mutex::new(());
    let _adding = ADDING.lock().unwrap_or_else(PoisonError::into_inner);
    add_stub(CLOSURE_GATE, add_closure(closure))
}

fn add_closure(closure: Closure) -> u32 {
    let mut closures = CLOSURES.write().unwrap_or_else(PoisonError::into_inner);
    closures.push(Box::leak(Box::new(closure)));
    closures.len() as u32 - 1
}

unsafe extern "sysv64" fn run_closure(frame: *mut Frame, number: u32) {
    let closure = {
        let closures = CLOSURES.read().unwrap_or_else(PoisonError::into_inner);
        closures[number as usize]
    };
    closure(unsafe { &mut *frame });
}

const SAVED: usize = size_of::<Frame>();
const RESERVED: usize = SAVED + 32;

#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn enter_closure() {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "sub rsp, {reserved}",
        "mov [rsp + {whole}], rdi",
        "mov [rsp + {whole} + 8], rsi",
        "mov [rsp + {whole} + 16], rdx",
        "mov [rsp + {whole} + 24], rcx",
        "mov [rsp + {whole} + 32], r8",
        "mov [rsp + {whole} + 40], r9",
        "mov [rsp + {extra}], r10",
        "lea r10, [rbp + 16]",
        "mov [rsp + {stack}], r10",
        "movaps [rsp + {vectors}], xmm0",
        "movaps [rsp + {vectors} + 16], xmm1",
        "movaps [rsp + {vectors} + 32], xmm2",
        "movaps [rsp + {vectors} + 48], xmm3",
        "movaps [rsp + {vectors} + 64], xmm4",
        "movaps [rsp + {vectors} + 80], xmm5",
        "movaps [rsp + {vectors} + 96], xmm6",
        "movaps [rsp + {vectors} + 112], xmm7",
        "mov [rsp + {saved}], rbx",
        "mov [rsp + {saved} + 8], r11",
        "mov rbx, fs:[{slot}]",
        "test rbx, rbx",
        "jnz 2f",
        "call {attach}",
        "test rax, rax",
        "jnz 3f",
        "ud2",
        "3:",
        "mov rbx, rax",
        "2:",
        "mov r10, [rbx + {guest_stack}]",
        "mov [rsp + {saved} + 16], r10",
        "mov [rbx + {guest_stack}], rsp",
        "mov rdi, rsp",
        "mov esi, [rsp + {saved} + 8]",
        "mov r11, [rbx + {host_base}]",
        "wrfsbase r11",
        "mov rsp, [rbx + {host_stack}]",
        "call {run}",
        "mov r11, [rbx + {guest_base}]",
        "wrfsbase r11",
        "lea rsp, [rbp - {reserved}]",
        "mov r10, [rsp + {saved} + 16]",
        "mov [rbx + {guest_stack}], r10",
        "mov rbx, [rsp + {saved}]",
        "mov rax, [rsp + {whole}]",
        "mov rdx, [rsp + {whole} + 8]",
        "movaps xmm0, [rsp + {vectors}]",
        "movaps xmm1, [rsp + {vectors} + 16]",
        "leave",
        "ret",
        reserved = const RESERVED,
        saved = const SAVED,
        whole = const offset_of!(Frame, whole),
        stack = const offset_of!(Frame, stack),
        extra = const offset_of!(Frame, extra),
        vectors = const offset_of!(Frame, vectors),
        slot = const SLOT,
        attach = sym attach,
        run = sym run_closure,
        guest_base = const offset_of!(Thread, guest_base),
        host_base = const offset_of!(Thread, host_base),
        guest_stack = const offset_of!(Thread, guest_stack),
        host_stack = const offset_of!(Thread, host_stack),
    )
}

/// Calls a function of the program with everything a function can find, `words`
/// of which lie at the stack of the frame. Its results are in the frame
/// afterwards.
///
/// # Safety
///
/// `function` has to be the address of a function of the program that takes
/// these arguments, and is called from a function the program called.
pub unsafe fn call_with_frame(function: u64, frame: &mut Frame, words: usize) {
    let thread = Thread::current();
    assert!(!thread.is_null(), "thread has no part in the program");
    unsafe { enter_with_frame(function, frame, words, thread) };
}

#[unsafe(naked)]
unsafe extern "sysv64" fn enter_with_frame(
    function: u64,
    frame: &mut Frame,
    words: usize,
    thread: *mut Thread,
) {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push r12",
        "push qword ptr [rcx + {host_stack}]",
        "mov rbx, rcx",
        "mov r12, rsi",
        "mov r11, rsp",
        "and r11, -16",
        "mov [rbx + {host_stack}], r11",
        "mov r11, [rbx + {guest_base}]",
        "wrfsbase r11",
        "mov r11, rdi",
        "mov rsp, [rbx + {guest_stack}]",
        "sub rsp, 128",
        "and rsp, -16",
        "test edx, 1",
        "jz 2f",
        "sub rsp, 8",
        "2:",
        "mov r10, [r12 + {stack}]",
        "3:",
        "test rdx, rdx",
        "jz 4f",
        "push qword ptr [r10 + rdx * 8 - 8]",
        "dec rdx",
        "jmp 3b",
        "4:",
        "movaps xmm0, [r12 + {vectors}]",
        "movaps xmm1, [r12 + {vectors} + 16]",
        "movaps xmm2, [r12 + {vectors} + 32]",
        "movaps xmm3, [r12 + {vectors} + 48]",
        "movaps xmm4, [r12 + {vectors} + 64]",
        "movaps xmm5, [r12 + {vectors} + 80]",
        "movaps xmm6, [r12 + {vectors} + 96]",
        "movaps xmm7, [r12 + {vectors} + 112]",
        "mov rdi, [r12 + {whole}]",
        "mov rsi, [r12 + {whole} + 8]",
        "mov rdx, [r12 + {whole} + 16]",
        "mov rcx, [r12 + {whole} + 24]",
        "mov r8, [r12 + {whole} + 32]",
        "mov r9, [r12 + {whole} + 40]",
        "mov r10, [r12 + {extra}]",
        "mov eax, 8",
        "call r11",
        "mov r11, [rbx + {host_base}]",
        "wrfsbase r11",
        "mov [r12 + {whole}], rax",
        "mov [r12 + {whole} + 8], rdx",
        "movaps [r12 + {vectors}], xmm0",
        "movaps [r12 + {vectors} + 16], xmm1",
        "lea rsp, [rbp - 24]",
        "pop qword ptr [rbx + {host_stack}]",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
        whole = const offset_of!(Frame, whole),
        stack = const offset_of!(Frame, stack),
        extra = const offset_of!(Frame, extra),
        vectors = const offset_of!(Frame, vectors),
        guest_base = const offset_of!(Thread, guest_base),
        host_base = const offset_of!(Thread, host_base),
        guest_stack = const offset_of!(Thread, guest_stack),
        host_stack = const offset_of!(Thread, host_stack),
    )
}

/// Looks at a fault before the program does, and returns whether it changed
/// where the thread goes on. It is a signal handler, and the state of the
/// host's thread is only there if the host was interrupted.
pub type FaultHook = extern "C" fn(i32, *const libc::siginfo_t, *mut libc::ucontext_t) -> bool;

static FAULT_HOOK: AtomicU64 = AtomicU64::new(0);

/// Has faults looked at first. The program has to have a handler for them.
pub fn look_at_faults(hook: FaultHook) {
    FAULT_HOOK.store(hook as usize as u64, Ordering::Release);
}

pub(crate) unsafe extern "sysv64" fn look_at_fault(
    signal: i32,
    information: *const libc::siginfo_t,
    context: *mut libc::ucontext_t,
) -> bool {
    let hook = FAULT_HOOK.load(Ordering::Acquire);
    unsafe {
        redirect(information, context)
            || hook != 0 && {
                let hook: FaultHook = std::mem::transmute(hook as usize);
                hook(signal, information, context)
            }
    }
}

static FOREIGN_NUMBER: AtomicU32 = AtomicU32::new(0);
static IS_FOREIGN: AtomicU64 = AtomicU64::new(0);

/// Has a closure answer calls of the program that go to addresses the
/// processor refuses to run. The address is in the frame's extra register.
/// `is_foreign` tells which addresses those are, and is asked by a signal
/// handler: it may only look at memory.
pub fn answer_foreign_calls(is_foreign: extern "C" fn(u64) -> bool, closure: Closure) {
    FOREIGN_NUMBER.store(add_closure(closure), Ordering::Relaxed);
    IS_FOREIGN.store(is_foreign as usize as u64, Ordering::Release);
}

unsafe fn redirect(info: *const libc::siginfo_t, context: *mut libc::ucontext_t) -> bool {
    unsafe {
        let is_foreign = IS_FOREIGN.load(Ordering::Acquire);
        let registers = &mut (*context).uc_mcontext.gregs;
        let address = registers[libc::REG_RIP as usize] as u64;
        if is_foreign == 0 || (*info).si_addr() as u64 != address {
            return false;
        }
        let is_foreign: extern "C" fn(u64) -> bool = std::mem::transmute(is_foreign as usize);
        if !is_foreign(address) {
            return false;
        }
        registers[libc::REG_R10 as usize] = address as i64;
        registers[libc::REG_R11 as usize] = FOREIGN_NUMBER.load(Ordering::Relaxed).into();
        registers[libc::REG_RIP as usize] = enter_closure as *const () as i64;
        true
    }
}
