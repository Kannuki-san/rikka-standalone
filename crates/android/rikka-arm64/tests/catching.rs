use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use rikka_arm64::{Context, HostState, Stop, Translator};

struct Running {
    translator: *const Translator,
    context: *mut Context,
}

static RUNNING: AtomicPtr<Running> = AtomicPtr::new(ptr::null_mut());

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

extern "C" fn catch(
    _: i32,
    information: *const libc::siginfo_t,
    context: *mut libc::ucontext_t,
) {
    const BY_KERNEL: i32 = 128;
    unsafe {
        let context = &mut (*context).uc_mcontext;
        let vectors = (*context.fpregs)._xmm;
        let host = HostState {
            pc: context.gregs[libc::REG_RIP as usize] as u64,
            general: ORDER.map(|register| context.gregs[register as usize] as u64),
            vectors: vectors.map(|vector| std::mem::transmute(vector.element)),
            flags: context.gregs[libc::REG_EFL as usize] as u64,
            is_address_unknown: (*information).si_code == BY_KERNEL,
        };
        let running = &*RUNNING.load(Ordering::Relaxed);
        let way_out = (*running.translator).catch(&mut *running.context, &host);
        let (pc, stack) = way_out.expect("the fault is in translated code");
        context.gregs[libc::REG_RIP as usize] = pc as i64;
        context.gregs[libc::REG_RSP as usize] = stack as i64;
    }
}

pub unsafe fn run(translator: &Translator, context: &mut Context) -> Stop {
    let mut running = Running {
        translator,
        context,
    };
    RUNNING.store(&raw mut running, Ordering::Relaxed);
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = catch as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO;
        libc::sigaction(libc::SIGSEGV, &action, ptr::null_mut());
        translator.run(context)
    }
}
