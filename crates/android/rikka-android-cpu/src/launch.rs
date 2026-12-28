use std::arch::{asm, naked_asm};
use std::convert::Infallible;
use std::ffi::{CString, OsStr, OsString};
use std::io;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::command::show_command;
use crate::frame::enter_closure;
use crate::gate::{GATE, HostFunction, enter_host, serve};
use crate::mapping::{Mapped, map_at};
use crate::patches::{name_program, redirect_set_action};
use crate::prepare::{LEFT_OUT, SET_ACTION_DOOR, prepare};
use crate::signals::{reset, set_action_entry};
use crate::thread::{Thread, start_usher};

const LINKER: &str = "/system/bin/linker64";
const PLATFORM: &str = "x86_64";
const DOORS_LEN: usize = 4096;
const HOST_STACK: usize = 8 << 20;
const HEADER_LEN: u64 = 56;
const MINIMAL_SIGNAL_STACK: u64 = 51;

static PROGRAM_ENTRY: AtomicU64 = AtomicU64::new(0);
static FIRST: AtomicU64 = AtomicU64::new(0);

/// Why a program does not begin.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to read {0}")]
    Read(PathBuf, #[source] io::Error),
    #[error("{0} is no program for this machine")]
    Image(PathBuf, #[source] rikka_android_elf::Error),
    #[error("failed to map memory")]
    Memory(#[source] io::Error),
    #[error("failed to prepare the dynamic linker of android")]
    Linker(#[source] io::Error),
    #[error("failed to start a thread")]
    Thread(#[source] io::Error),
    #[error("argument contains a zero byte")]
    Argument,
}

/// A program of Android that is about to take over the calling thread.
#[derive(Debug)]
pub struct Launch {
    program: PathBuf,
    arguments: Vec<OsString>,
    environment: Vec<OsString>,
    functions: Vec<HostFunction>,
    left_out: Vec<(&'static str, &'static str)>,
}

impl Launch {
    /// Begins with the path of a program, as this process sees it.
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            environment: Vec::new(),
            functions: vec![HostFunction::new(prepare as *const (), 0)],
            left_out: Vec::new(),
        }
    }

    /// Adds arguments, the first of which is the program's name.
    #[must_use]
    pub fn arguments(mut self, arguments: impl IntoIterator<Item: Into<OsString>>) -> Self {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }

    /// Makes a function of a library do nothing. The program has to be linked
    /// with the library.
    #[must_use]
    pub fn without(mut self, library: &'static str, function: &'static str) -> Self {
        self.left_out.push((library, function));
        self
    }

    /// Adds a variable to the environment, which begins empty.
    #[must_use]
    pub fn variable(mut self, name: &str, value: impl AsRef<OsStr>) -> Self {
        let mut variable = OsString::from(name);
        variable.push("=");
        variable.push(value);
        self.environment.push(variable);
        self
    }

    /// Lets the program call a function, and returns its number.
    pub fn serve(&mut self, function: HostFunction) -> u32 {
        self.functions.push(function);
        self.functions.len() as u32 - 1
    }

    /// Turns this thread into the first of the program. The process must have
    /// no other threads that the program could disturb, and ends with it.
    pub fn enter(self) -> Result<Infallible, Error> {
        let program = Mapped::load(&self.program)?;
        let linker = Mapped::load(LINKER.as_ref())?;
        open_doors().map_err(Error::Memory)?;
        redirect_set_action(&linker).map_err(Error::Linker)?;
        name_program(&linker, self.program.as_os_str().as_bytes()).map_err(Error::Linker)?;
        serve(self.functions).map_err(Error::Memory)?;
        let host_stack = map_at(
            std::ptr::null_mut(),
            HOST_STACK,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_STACK,
            None,
        )
        .map_err(Error::Memory)?;
        let block = Block::new(&self.program, &self.arguments, &self.environment)?;
        let auxiliary = auxiliary(&program, &linker, &block);
        show_command(block.argument_text.clone(), block.environment_text.clone())
            .map_err(Error::Memory)?;
        LEFT_OUT.set(self.left_out).ok();
        PROGRAM_ENTRY.store(program.entry(), Ordering::Relaxed);
        begin_quietly().map_err(Error::Thread)?;
        reset();
        let thread = Thread::new(crate::raw::thread_base(), (host_stack + HOST_STACK) as u64);
        unsafe {
            let thread = Box::into_raw(Box::new(thread));
            FIRST.store(thread as u64, Ordering::Relaxed);
            Thread::make_current(thread);
            block.enter(auxiliary, linker.entry())
        }
    }
}

fn begin_quietly() -> io::Result<()> {
    unsafe {
        let mut all = std::mem::zeroed();
        let mut before = std::mem::zeroed();
        libc::sigfillset(&mut all);
        libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut before);
        let started = start_usher();
        libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
        started
    }
}

fn open_doors() -> io::Result<()> {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE;
    let protection = libc::PROT_READ | libc::PROT_WRITE;
    let doors = map_at(GATE as *mut u8, DOORS_LEN, protection, flags, None)? as *mut u64;
    unsafe {
        doors.write(enter_host as *const () as u64);
        doors.add(1).write(set_action_entry as *const () as u64);
        doors.add(2).write(enter_closure as *const () as u64);
        SET_ACTION_DOOR.store(doors.add(1) as u64, Ordering::Relaxed);
        match libc::mprotect(doors.cast(), DOORS_LEN, libc::PROT_READ) {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

fn auxiliary(program: &Mapped, linker: &Mapped, block: &Block) -> Vec<(u64, u64)> {
    let of_host = |kind| (kind, unsafe { libc::getauxval(kind) });
    let headers = program.image.headers_address().unwrap_or_default();
    vec![
        (libc::AT_PHDR, program.base + headers),
        (libc::AT_PHENT, HEADER_LEN),
        (libc::AT_PHNUM, program.image.header_count.into()),
        (libc::AT_BASE, linker.base),
        (libc::AT_ENTRY, begin_program as *const () as u64),
        (libc::AT_EXECFN, block.program),
        (libc::AT_PLATFORM, block.platform),
        (libc::AT_SECURE, 0),
        of_host(libc::AT_PAGESZ),
        of_host(libc::AT_RANDOM),
        of_host(libc::AT_SYSINFO_EHDR),
        of_host(libc::AT_HWCAP),
        of_host(libc::AT_HWCAP2),
        of_host(libc::AT_CLKTCK),
        of_host(libc::AT_UID),
        of_host(libc::AT_EUID),
        of_host(libc::AT_GID),
        of_host(libc::AT_EGID),
        of_host(MINIMAL_SIGNAL_STACK),
        (libc::AT_NULL, 0),
    ]
}

/// The texts a program begins with, one behind the other, for programs change
/// their name by writing over them.
struct Block {
    arguments: Vec<u64>,
    environment: Vec<u64>,
    program: u64,
    platform: u64,
    /// Where the texts of the arguments and of the environment lie.
    argument_text: Range<u64>,
    environment_text: Range<u64>,
}

impl Block {
    fn new(
        program: &std::path::Path,
        arguments: &[OsString],
        environment: &[OsString],
    ) -> Result<Self, Error> {
        let mut text = Vec::new();
        let mut add = |part: &OsStr| {
            let part = CString::new(part.as_bytes()).map_err(|_| Error::Argument)?;
            let at = text.len() as u64;
            text.extend(part.into_bytes_with_nul());
            Ok(at)
        };
        let mut arguments: Vec<u64> = arguments
            .iter()
            .map(|argument| add(argument))
            .collect::<Result<_, Error>>()?;
        let mut environment: Vec<u64> = environment
            .iter()
            .map(|variable| add(variable))
            .collect::<Result<_, Error>>()?;
        let environment_start = environment.first().copied();
        let program = add(program.as_os_str())?;
        let platform = add(PLATFORM.as_ref())?;
        let start = text.leak().as_ptr() as u64;
        for place in arguments.iter_mut().chain(&mut environment) {
            *place += start;
        }
        Ok(Self {
            arguments,
            environment,
            program: start + program,
            platform: start + platform,
            argument_text: start..start + environment_start.unwrap_or(program),
            environment_text: start + environment_start.unwrap_or(program)..start + program,
        })
    }

    unsafe fn enter(self, auxiliary: Vec<(u64, u64)>, entry: u64) -> ! {
        let mut words = vec![self.arguments.len() as u64];
        words.extend(self.arguments);
        words.push(0);
        words.extend(self.environment);
        words.push(0);
        words.extend(
            auxiliary
                .into_iter()
                .flat_map(|(kind, value)| [kind, value]),
        );
        unsafe {
            asm!(
                "lea rax, [rcx * 8]",
                "sub rsp, rax",
                "sub rsp, 256",
                "and rsp, -16",
                "mov rdi, rsp",
                "cld",
                "rep movsq",
                "xor edx, edx",
                "xor ebp, ebp",
                "jmp r8",
                in("r8") entry,
                in("rcx") words.len(),
                in("rsi") words.as_ptr(),
                options(noreturn),
            )
        }
    }
}

/// Where the dynamic linker jumps to instead of the program itself.
#[unsafe(naked)]
unsafe extern "sysv64" fn begin_program() {
    naked_asm!(
        "mov rbx, rsp",
        "and rsp, -16",
        "call {adopt}",
        "xor r11d, r11d",
        "call {enter_host}",
        "mov rsp, rbx",
        "xor edx, edx",
        "xor ebp, ebp",
        "jmp [rip + {entry}]",
        adopt = sym adopt,
        enter_host = sym enter_host,
        entry = sym PROGRAM_ENTRY,
    )
}

unsafe extern "sysv64" fn adopt() {
    let thread = FIRST.load(Ordering::Relaxed) as *mut Thread;
    unsafe {
        (*thread).guest_base = crate::raw::thread_base();
        Thread::make_current(thread);
    }
}
