use std::arch::naked_asm;
use std::fs::File;
use std::io;
use std::mem::offset_of;
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::mapping::map_at;
use crate::thread::{SLOT, Thread, attach};

/// The address in the lowest 2 GiB at which functions of the program find
/// where to enter the host.
pub const GATE: u32 = 0x1_0000;

/// A function of the host that the program can call.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct HostFunction {
    address: *const (),
    stack_words: u32,
    /// The argument in a register that is always zero for the host, counted from
    /// one, or zero if there is none.
    ignored: u32,
}

unsafe impl Send for HostFunction {}
unsafe impl Sync for HostFunction {}

impl HostFunction {
    /// A function of the C calling convention that takes `stack_words` of its
    /// arguments on the stack: those behind the sixth whole number and the
    /// eighth floating-point number.
    #[must_use]
    pub const fn new(address: *const (), stack_words: u8) -> Self {
        Self {
            address,
            stack_words: stack_words as u32,
            ignored: 0,
        }
    }

    /// Hides one of the first six whole arguments from the host, which gets zero
    /// instead.
    #[must_use]
    pub const fn ignoring(mut self, argument: usize) -> Self {
        assert!(argument < REGISTERS);
        self.ignored = argument as u32 + 1;
        self
    }
}

const REGISTERS: usize = 6;
const MOST_FUNCTIONS: usize = 1 << 18;
const STUB_LEN: usize = 16;

static FUNCTIONS: AtomicPtr<HostFunction> = AtomicPtr::new(ptr::null_mut());
/// Where the program runs the stubs, and where the same memory is written, for
/// other threads run some while new ones are added.
static STUBS: AtomicU64 = AtomicU64::new(0);
static DRAFTS: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);
static STUB_COUNT: AtomicU32 = AtomicU32::new(0);

/// Prepares the table of functions, and room for more of them.
pub(crate) fn serve(functions: Vec<HostFunction>) -> io::Result<()> {
    let room = map_at(
        ptr::null_mut(),
        MOST_FUNCTIONS * size_of::<HostFunction>(),
        libc::PROT_READ | libc::PROT_WRITE,
        libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
        None,
    )? as *mut HostFunction;
    let count = functions.len();
    unsafe { ptr::copy_nonoverlapping(functions.as_ptr(), room, count) };
    let memory = unsafe { libc::memfd_create(c"rikka-stubs".as_ptr(), libc::MFD_CLOEXEC) };
    if memory < 0 {
        return Err(io::Error::last_os_error());
    }
    let memory = File::from(unsafe { OwnedFd::from_raw_fd(memory) });
    let len = MOST_FUNCTIONS * STUB_LEN;
    memory.set_len(len as u64)?;
    let views = [
        (&DRAFTS, libc::PROT_READ | libc::PROT_WRITE),
        (&STUBS, libc::PROT_READ | libc::PROT_EXEC),
    ];
    for (place, protection) in views {
        let view = map_at(
            ptr::null_mut(),
            len,
            protection,
            libc::MAP_SHARED,
            Some((&memory, 0)),
        )?;
        place.store(view as u64, Ordering::Release);
    }
    COUNT.store(count as u32, Ordering::Release);
    FUNCTIONS.store(room, Ordering::Release);
    Ok(())
}

/// Makes a function of the host callable by its address, and returns that. Such
/// functions stay forever, so each should be made once.
pub fn guest_pointer(function: HostFunction) -> Option<u64> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let functions = FUNCTIONS.load(Ordering::Acquire);
    let number = COUNT.fetch_add(1, Ordering::AcqRel);
    if number as usize >= MOST_FUNCTIONS || functions.is_null() {
        return None;
    }
    unsafe { functions.add(number as usize).write(function) };
    write_stub(stub(GATE, number, function.ignored))
}

/// Makes a stub that hands its number to whoever is at a gate.
pub(crate) fn add_stub(gate: u32, number: u32) -> Option<u64> {
    write_stub(stub(gate, number, 0))
}

fn write_stub(stub: [u8; STUB_LEN]) -> Option<u64> {
    let index = STUB_COUNT.fetch_add(1, Ordering::AcqRel) as usize;
    let stubs = STUBS.load(Ordering::Acquire);
    if index >= MOST_FUNCTIONS || stubs == 0 {
        return None;
    }
    let at = (index * STUB_LEN) as u64;
    let draft = (DRAFTS.load(Ordering::Acquire) + at) as *mut [u8; STUB_LEN];
    unsafe { draft.write(stub) };
    Some(stubs + at)
}

fn stub(gate: u32, number: u32, ignored: u32) -> [u8; STUB_LEN] {
    let zeroing: &[u8] = match ignored {
        1 => &[0x31, 0xff],
        2 => &[0x31, 0xf6],
        3 => &[0x31, 0xd2],
        4 => &[0x31, 0xc9],
        5 => &[0x45, 0x31, 0xc0],
        6 => &[0x45, 0x31, 0xc9],
        _ => &[],
    };
    let mut stub = [0xcc; STUB_LEN];
    let parts = [
        zeroing,
        &[0x41, 0xbb],
        &number.to_le_bytes(),
        &[0xff, 0x24, 0x25],
        &gate.to_le_bytes(),
    ];
    let mut at = 0;
    for part in parts {
        stub[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    stub
}

#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn enter_host() {
    naked_asm!(
        "mov r10, fs:[{slot}]",
        "test r10, r10",
        "jz 5f",
        "2:",
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push qword ptr [r10 + {guest_stack}]",
        "mov rbx, r10",
        "mov r10, [rip + {functions}]",
        "shl r11, 4",
        "add r10, r11",
        "mov [rbx + {guest_stack}], rsp",
        "mov r11, [rbx + {host_base}]",
        "wrfsbase r11",
        "mov rsp, [rbx + {host_stack}]",
        "mov r11d, [r10 + 8]",
        "test r11, r11",
        "jz 4f",
        "test r11, 1",
        "jz 3f",
        "sub rsp, 8",
        "3:",
        "push qword ptr [rbp + r11 * 8 + 8]",
        "dec r11",
        "jnz 3b",
        "4:",
        "call [r10]",
        "mov r11, [rbx + {guest_base}]",
        "wrfsbase r11",
        "lea rsp, [rbp - 16]",
        "pop qword ptr [rbx + {guest_stack}]",
        "pop rbx",
        "pop rbp",
        "ret",
        "5:",
        "push rbp",
        "mov rbp, rsp",
        "push rdi",
        "push rsi",
        "push rdx",
        "push rcx",
        "push r8",
        "push r9",
        "push r11",
        "sub rsp, 136",
        "and rsp, -16",
        "movaps [rsp], xmm0",
        "movaps [rsp + 16], xmm1",
        "movaps [rsp + 32], xmm2",
        "movaps [rsp + 48], xmm3",
        "movaps [rsp + 64], xmm4",
        "movaps [rsp + 80], xmm5",
        "movaps [rsp + 96], xmm6",
        "movaps [rsp + 112], xmm7",
        "call {attach}",
        "mov r10, rax",
        "movaps xmm0, [rsp]",
        "movaps xmm1, [rsp + 16]",
        "movaps xmm2, [rsp + 32]",
        "movaps xmm3, [rsp + 48]",
        "movaps xmm4, [rsp + 64]",
        "movaps xmm5, [rsp + 80]",
        "movaps xmm6, [rsp + 96]",
        "movaps xmm7, [rsp + 112]",
        "lea rsp, [rbp - 56]",
        "pop r11",
        "pop r9",
        "pop r8",
        "pop rcx",
        "pop rdx",
        "pop rsi",
        "pop rdi",
        "pop rbp",
        "test r10, r10",
        "jnz 2b",
        "ud2",
        slot = const SLOT,
        functions = sym FUNCTIONS,
        attach = sym attach,
        guest_base = const offset_of!(Thread, guest_base),
        host_base = const offset_of!(Thread, host_base),
        guest_stack = const offset_of!(Thread, guest_stack),
        host_stack = const offset_of!(Thread, host_stack),
    )
}

/// Calls a function of the program from a function the program called.
///
/// # Safety
///
/// `function` has to be the address of a function of the program that takes
/// these arguments.
pub unsafe fn call_guest(function: u64, arguments: [u64; 6]) -> u64 {
    let thread = Thread::current();
    assert!(!thread.is_null(), "thread has no part in the program");
    unsafe { enter_guest(function, &arguments, thread) }
}

#[unsafe(naked)]
unsafe extern "sysv64" fn enter_guest(
    function: u64,
    arguments: &[u64; 6],
    thread: *mut Thread,
) -> u64 {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push qword ptr [rdx + {host_stack}]",
        "mov rbx, rdx",
        "mov rax, rdi",
        "mov r10, rsi",
        "mov r11, rsp",
        "and r11, -16",
        "mov [rbx + {host_stack}], r11",
        "mov rdi, [r10]",
        "mov rsi, [r10 + 8]",
        "mov rdx, [r10 + 16]",
        "mov rcx, [r10 + 24]",
        "mov r8, [r10 + 32]",
        "mov r9, [r10 + 40]",
        "mov r11, [rbx + {guest_base}]",
        "wrfsbase r11",
        "mov rsp, [rbx + {guest_stack}]",
        "sub rsp, 128",
        "and rsp, -16",
        "call rax",
        "mov r11, [rbx + {host_base}]",
        "wrfsbase r11",
        "lea rsp, [rbp - 16]",
        "pop qword ptr [rbx + {host_stack}]",
        "pop rbx",
        "pop rbp",
        "ret",
        guest_base = const offset_of!(Thread, guest_base),
        host_base = const offset_of!(Thread, host_base),
        guest_stack = const offset_of!(Thread, guest_stack),
        host_stack = const offset_of!(Thread, host_stack),
    )
}
