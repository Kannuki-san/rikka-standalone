use std::ffi::{CStr, CString, c_char};
use std::fs;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};

use rikka_android_cpu::guest_symbol;
use rikka_android_elf::{Image, Machine};
use rikka_arm64::{CAPABILITIES, Cpu, Translator, is_supported};

use crate::foreign::{FOLDER, IMPORTS, PROGRAM, SYSTEM_FOLDER};
use crate::memory;
use crate::pages;
use crate::thread::{Child, Halted, Thread};
use crate::{Error, Result};

const HELPER: &str = "rikka-arm64";
const STACK_LEN: u64 = 8 << 20;
const C_LIBRARY: &str = "/bionic/libc.so";
const NAME: &CStr = c"/system/bin/app_process64";
const PLATFORM: &CStr = c"aarch64";
const PAGE: u64 = 4096;
const HEADER_LEN: u64 = 56;

/// The functions of the dynamic linker and of our program for ARM64.
#[derive(Debug)]
pub(crate) struct Program {
    pub(crate) open: u64,
    pub(crate) find: u64,
    pub(crate) error: u64,
    pub(crate) close: u64,
    pub(crate) open_in: u64,
    pub(crate) create_namespace: u64,
    pub(crate) link_namespaces: u64,
    pub(crate) exported_namespace: u64,
    pub(crate) create_thread: u64,
    pub(crate) back: u64,
    pub(crate) adopted: u64,
}

impl Program {
    const LEN: usize = IMPORTS.len() + 2;

    unsafe fn read(table: *const [u64; Self::LEN]) -> Self {
        let [
            open,
            find,
            error,
            close,
            open_in,
            create_namespace,
            link_namespaces,
            exported_namespace,
            create_thread,
            back,
            adopted,
        ] = unsafe { table.read() };
        Self {
            open,
            find,
            error,
            close,
            open_in,
            create_namespace,
            link_namespaces,
            exported_namespace,
            create_thread,
            back,
            adopted,
        }
    }
}

static TRANSLATOR: OnceLock<Translator> = OnceLock::new();
static PROGRAM_THERE: OnceLock<Program> = OnceLock::new();
static IS_READY: AtomicBool = AtomicBool::new(false);
static HELP: Mutex<Option<Sender<Request>>> = Mutex::new(None);

struct Request {
    thread: i32,
    answer: Sender<Child>,
}

pub(crate) fn translator() -> &'static Translator {
    TRANSLATOR
        .get()
        .expect("a translator is made before anything runs")
}

pub(crate) fn program() -> &'static Program {
    PROGRAM_THERE
        .get()
        .expect("the program begins before anything is asked of it")
}

/// Whether the dynamic linker is done with its own beginning.
pub(crate) fn is_ready() -> bool {
    IS_READY.load(Ordering::Acquire)
}

/// Has the dynamic linker for ARM64 begin in this process, on a thread that
/// afterwards makes others fit to run instructions.
pub(crate) fn start() -> Result<()> {
    static STARTING: Mutex<()> = Mutex::new(());
    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    if is_ready() {
        return Ok(());
    }
    if !is_supported() {
        return Err(Error::Processor);
    }
    pages::reserve().map_err(Error::Memory)?;
    let translator = Translator::new(|address| pages::contain(address)).map_err(Error::Memory)?;
    TRANSLATOR.set(translator).ok();
    let environment = environment();
    let (started, starts) = channel();
    let (help, requests) = channel();
    let helper = std::thread::Builder::new().name(HELPER.to_owned());
    without_signals(|| helper.spawn(move || help_threads(&environment, &started, &requests)))
        .map_err(Error::Thread)?;
    starts.recv().map_err(|_| Error::Linker)??;
    *HELP.lock().unwrap_or_else(PoisonError::into_inner) = Some(help);
    IS_READY.store(true, Ordering::Release);
    Ok(())
}

fn without_signals<T>(work: impl FnOnce() -> T) -> T {
    unsafe {
        let mut all = std::mem::zeroed();
        let mut before = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
        let result = work();
        libc::pthread_sigmask(libc::SIG_SETMASK, &before, ptr::null_mut());
        result
    }
}

fn help_threads(
    environment: &[CString],
    started: &Sender<Result<()>>,
    requests: &Receiver<Request>,
) {
    let mut thread = match begin(environment) {
        Ok(thread) => thread,
        Err(error) => {
            started.send(Err(error)).ok();
            return;
        }
    };
    thread.enter();
    started.send(Ok(())).ok();
    for request in requests {
        let child = thread.create_child(request.thread);
        request.answer.send(child).ok();
    }
}

/// Makes the state a new thread for ARM64 begins with, which the thread with
/// that number is to have.
pub(crate) fn child_for(thread: i32) -> Child {
    let help = HELP.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let (answer, answers) = channel();
    let request = Request { thread, answer };
    let asked = help.and_then(|help| help.send(request).ok());
    asked
        .and_then(|()| answers.recv().ok())
        .expect("the helper runs as long as the process")
}

fn environment() -> Vec<CString> {
    let Some(place) = guest_symbol(C_LIBRARY, "environ") else {
        return Vec::new();
    };
    let mut variables = Vec::new();
    unsafe {
        let mut next = (place as *const *const *const c_char).read();
        while !next.is_null() && !(*next).is_null() {
            variables.push(CStr::from_ptr(*next).to_owned());
            next = next.add(1);
        }
    }
    variables
}

/// An image where this process can read but not run it.
struct Mapped {
    base: u64,
    image: Image,
}

impl Mapped {
    fn load(path: &str) -> Result<Self> {
        let bytes = fs::read(path).map_err(|error| Error::Read(path.to_owned(), error))?;
        let image = Image::parse(&bytes, Machine::Arm64)
            .map_err(|error| Error::Image(path.to_owned(), error))?;
        let base = map(image.len())?;
        for segment in &image.segments {
            let start = segment.offset as usize;
            let part = bytes.get(start..start + segment.file_len as usize);
            let part = part.ok_or_else(|| {
                Error::Image(path.to_owned(), rikka_android_elf::Error::Truncated)
            })?;
            let to = (base + segment.address) as *mut u8;
            unsafe { ptr::copy_nonoverlapping(part.as_ptr(), to, part.len()) };
        }
        for segment in &image.segments {
            let mut protection = libc::PROT_READ;
            protection |= if segment.is_writable { libc::PROT_WRITE } else { 0 };
            protection |= if segment.is_executable { libc::PROT_EXEC } else { 0 };
            let start = base + segment.file_pages().start;
            let len = base + segment.zero_pages().end - start;
            unsafe { memory::protect([start, len, protection as u64, 0, 0, 0]) };
        }
        Ok(Self { base, image })
    }
}

fn map(len: u64) -> Result<u64> {
    let protection = (libc::PROT_READ | libc::PROT_WRITE) as u64;
    let flags = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE) as u64;
    let start = unsafe { memory::map([0, len, protection, flags, u64::MAX, 0]) };
    if memory::has_failed(start) {
        let error = std::io::Error::from_raw_os_error(-(start as i64) as i32);
        return Err(Error::Memory(error));
    }
    Ok(start)
}

/// Runs the dynamic linker until it hands over to our program.
fn begin(environment: &[CString]) -> Result<Thread> {
    let linker = Mapped::load(&format!("{SYSTEM_FOLDER}/linker64"))?;
    let program = Mapped::load(&format!("{FOLDER}/{PROGRAM}"))?;
    let stack = map(STACK_LEN)? + STACK_LEN;
    let mut cpu = Cpu::new();
    cpu.pc = linker.base + linker.image.entry;
    cpu.x[Cpu::STACK] = unsafe { write_beginning(stack, environment, &linker, &program) };
    let mut thread = Thread::new(cpu);
    match thread.run() {
        Halted::Begun(table) => {
            let program = unsafe { Program::read(table as *const _) };
            PROGRAM_THERE.set(program).ok();
            Ok(thread)
        }
        _ => Err(Error::Linker),
    }
}

/// Puts what a program begins with on a stack, and returns where that begins.
unsafe fn write_beginning(
    top: u64,
    environment: &[CString],
    linker: &Mapped,
    program: &Mapped,
) -> u64 {
    const RANDOM_LEN: u64 = 16;
    let mut at = top;
    let mut add = |text: &[u8]| {
        at -= text.len() as u64;
        unsafe { ptr::copy_nonoverlapping(text.as_ptr(), at as *mut u8, text.len()) };
        at
    };
    let name = add(NAME.to_bytes_with_nul());
    let platform = add(PLATFORM.to_bytes_with_nul());
    let variables: Vec<u64> = environment
        .iter()
        .map(|variable| add(variable.as_bytes_with_nul()))
        .collect();
    let random = (at - RANDOM_LEN) & !15;
    unsafe { libc::getrandom(random as *mut _, RANDOM_LEN as usize, 0) };
    let headers = program.image.headers_address().unwrap_or_default();
    let of_host = |kind| (kind, unsafe { libc::getauxval(kind) });
    let auxiliary = [
        (libc::AT_PHDR, program.base + headers),
        (libc::AT_PHENT, HEADER_LEN),
        (libc::AT_PHNUM, program.image.header_count.into()),
        (libc::AT_BASE, linker.base),
        (libc::AT_ENTRY, program.base + program.image.entry),
        (libc::AT_EXECFN, name),
        (libc::AT_PLATFORM, platform),
        (libc::AT_PAGESZ, PAGE),
        (libc::AT_RANDOM, random),
        (libc::AT_HWCAP, CAPABILITIES),
        (libc::AT_HWCAP2, 0),
        (libc::AT_SECURE, 0),
        of_host(libc::AT_CLKTCK),
        of_host(libc::AT_UID),
        of_host(libc::AT_EUID),
        of_host(libc::AT_GID),
        of_host(libc::AT_EGID),
        (libc::AT_NULL, 0),
    ];
    let mut words = vec![1, name, 0];
    words.extend(variables);
    words.push(0);
    words.extend(auxiliary.into_iter().flat_map(|(kind, value)| [kind, value]));
    let start = (random - words.len() as u64 * 8) & !15;
    unsafe { ptr::copy_nonoverlapping(words.as_ptr(), start as *mut u64, words.len()) };
    start
}
