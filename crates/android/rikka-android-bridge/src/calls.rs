use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::{Mutex, OnceLock, PoisonError};

use rikka_android_cpu::{Frame, call_guest, call_with_frame, guest_symbol};
use rikka_arm64::Cpu;

use crate::foreign::FIND_OBJECTS;
use crate::jni::JniCall;
use crate::pages;
use crate::thread::{Stub, Thread, call};

/// How many arguments behind those in registers are handed on. No function of
/// Android takes more, and there is always something to read there.
const STACK_WORDS: usize = 14;
const REGISTERS: usize = 6;
/// The registers ARM64 has arguments in that this machine has on the stack.
const EXTRA_REGISTERS: usize = 2;
const TARGETS: usize = 1024;

/// Finds functions of the machine's own dynamic linker.
fn linker_function(place: &OnceLock<u64>, name: &str) -> u64 {
    *place.get_or_init(|| {
        guest_symbol("/bionic/libdl.so", name)
            .unwrap_or_else(|| panic!("the dynamic linker has no function {name}"))
    })
}

fn open_library(name: &str) -> Option<u64> {
    static OPEN: OnceLock<u64> = OnceLock::new();
    static LIBRARIES: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
    let known = || LIBRARIES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(library) = known().as_ref().and_then(|known| known.get(name)) {
        return Some(*library);
    }
    let text = CString::new(name).ok()?;
    let arguments = [text.as_ptr() as u64, libc::RTLD_NOW as u64, 0, 0, 0, 0];
    let library = unsafe { call_guest(linker_function(&OPEN, "dlopen"), arguments) };
    if library == 0 {
        return None;
    }
    let mut libraries = known();
    let libraries = libraries.get_or_insert_default();
    libraries.insert(name.to_owned(), library);
    Some(library)
}

/// The address of what a public library of the machine exports.
pub(crate) fn find_symbol(library: &str, name: &str) -> Option<u64> {
    static FIND: OnceLock<u64> = OnceLock::new();
    let library = open_library(library)?;
    let text = CString::new(name).ok()?;
    let arguments = [library, text.as_ptr() as u64, 0, 0, 0, 0];
    let address = unsafe { call_guest(linker_function(&FIND, "dlsym"), arguments) };
    (address != 0).then_some(address)
}

/// Ends the calling thread, whatever it is at.
pub(crate) fn end_thread() -> ! {
    let end = guest_symbol("/bionic/libc.so", "pthread_exit");
    if let Some(end) = end {
        unsafe { call_guest(end, [0; 6]) };
    }
    unreachable!("a thread goes on after its end")
}

/// What answers a jump of instructions out of their own world.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Target {
    /// A function of the machine that finds its arguments in the same order.
    Function(u64),
    /// One of the runtime's functions with any number of arguments.
    Jni(JniCall),
    /// A stand-in wants the values of its objects, which are in a table.
    Objects {
        library: &'static str,
        table: u64,
    },
}

/// Those the calling thread has met, by the lowest bits of their addresses.
pub(crate) struct Targets(Box<[(u64, Option<Target>); TARGETS]>);

impl Default for Targets {
    fn default() -> Self {
        Self(Box::new([(0, None); TARGETS]))
    }
}

impl Targets {
    fn place(address: u64) -> usize {
        (address >> 4) as usize % TARGETS
    }

    pub(crate) fn known(&self, address: u64) -> Option<Target> {
        let (known, target) = self.0[Self::place(address)];
        target.filter(|_| known == address)
    }

    pub(crate) fn remember(&mut self, address: u64, target: Target) {
        self.0[Self::place(address)] = (address, Some(target));
    }
}

impl Target {
    pub(crate) fn find(address: u64) -> Self {
        if !pages::contain(address) {
            return JniCall::at(address).map_or(Self::Function(address), Self::Jni);
        }
        let stub = unsafe { Stub::at(address) };
        if stub.name == FIND_OBJECTS {
            return Self::Objects {
                library: stub.library,
                table: stub.near,
            };
        }
        match find_symbol(stub.library, stub.name) {
            Some(function) => Self::Function(function),
            None => panic!("{} has no function {}", stub.library, stub.name),
        }
    }

    pub(crate) fn call(self, thread: &mut Thread) {
        match self {
            Self::Function(address) => call_function(address, thread.cpu()),
            Self::Jni(jni) => jni.call(thread.cpu()),
            Self::Objects { library, table } => unsafe { fill_objects(library, table) },
        }
    }
}

fn call_function(address: u64, cpu: &mut Cpu) {
    let mut words = [0; EXTRA_REGISTERS + STACK_WORDS];
    let (registers, stack) = words.split_at_mut(EXTRA_REGISTERS);
    registers.copy_from_slice(&cpu.x[REGISTERS..REGISTERS + EXTRA_REGISTERS]);
    unsafe {
        let from = cpu.x[Cpu::STACK] as *const u64;
        ptr::copy_nonoverlapping(from, stack.as_mut_ptr(), STACK_WORDS);
    }
    let mut frame = Frame {
        stack: words.as_ptr() as u64,
        ..Frame::default()
    };
    frame.whole.copy_from_slice(&cpu.x[..REGISTERS]);
    frame.vectors.copy_from_slice(&cpu.v[..8]);
    unsafe { call_with_frame(address, &mut frame, words.len()) };
    cpu.x[..2].copy_from_slice(&frame.whole[..2]);
    cpu.v[..2].copy_from_slice(&frame.vectors[..2]);
}

unsafe fn fill_objects(library: &str, mut table: u64) {
    unsafe {
        while let [name, to, len] = (table as *const [u64; 3]).read()
            && name != 0
        {
            let name = CStr::from_ptr(name as *const _).to_string_lossy();
            match find_symbol(library, &name) {
                Some(from) => {
                    ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, len as usize);
                }
                None => tracing::warn!("{library} has no object {name}"),
            }
            table += size_of::<[u64; 3]>() as u64;
        }
    }
}

/// Answers a call of the machine that goes to instructions for ARM64, of which
/// nothing is known but where its arguments may be.
pub(crate) fn answer_unknown(frame: &mut Frame) {
    let words = unsafe { (frame.stack as *const [u64; EXTRA_REGISTERS + STACK_WORDS]).read() };
    let (registers, stack) = words.split_at(EXTRA_REGISTERS);
    let function = frame.extra;
    let arguments = *frame;
    let prepare = |cpu: &mut Cpu| {
        cpu.x[..REGISTERS].copy_from_slice(&arguments.whole);
        cpu.x[REGISTERS..REGISTERS + EXTRA_REGISTERS].copy_from_slice(registers);
        cpu.v[..8].copy_from_slice(&arguments.vectors);
        push(cpu, stack);
    };
    let finish = |cpu: &Cpu| {
        let mut whole = [0; REGISTERS];
        whole[..2].copy_from_slice(&cpu.x[..2]);
        (whole, [cpu.v[0], cpu.v[1]])
    };
    let (whole, vectors) = call(function, prepare, finish);
    frame.whole = whole;
    frame.vectors[..2].copy_from_slice(&vectors);
}

/// Puts words on the stack, the first of which is the lowest.
pub(crate) fn push(cpu: &mut Cpu, words: &[u64]) {
    let len = (words.len() as u64 * 8).next_multiple_of(16);
    let stack = cpu.x[Cpu::STACK] - len;
    unsafe { ptr::copy_nonoverlapping(words.as_ptr(), stack as *mut u64, words.len()) };
    cpu.x[Cpu::STACK] = stack;
}
