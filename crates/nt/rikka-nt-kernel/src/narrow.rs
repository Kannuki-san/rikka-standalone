use std::sync::Arc;

use rikka_nt_abi::layout::{
    loader_block, narrow_parameters, narrow_peb, narrow_teb, parameters, peb, teb,
};
use rikka_nt_abi::memory::PAGE_SIZE;
use rikka_nt_abi::{ClientId, Context, FloatingState, NtStatus, Plain};
use rikka_nt_image::{Headers, Machine};

use crate::cpu::{User, Vectors, copy_out};
use crate::images::LoadedImage;
use crate::memory::{AddressSpace, Protect, Stack};
use crate::process::Process;
use crate::services::copy_from;
use crate::session::{Session, read_flat};
use crate::thread::Thread;
use crate::{Error, Result};

pub(crate) const WIDE_STACK_RESERVE: usize = 0x4_0000;
pub(crate) const WIDE_STACK_COMMIT: usize = 0x4000;
pub(crate) const TEB_LEN: usize = 2 * PAGE_SIZE;
pub(crate) const REGISTERS_LEN: usize = 0x1000;
pub(crate) const PEB_OFFSET: u64 = PAGE_SIZE as u64;

const NTDLL: &str = "Windows\\SysWOW64\\ntdll.dll";
const LOADER_BLOCK: &str = "LdrSystemDllInitBlock";
const BASE_INDEX: usize = 6;
const ROUTINES: [(usize, &str); 8] = [
    (0, "LdrInitializeThunk"),
    (1, "KiUserExceptionDispatcher"),
    (2, "KiUserApcDispatcher"),
    (3, "KiUserCallbackDispatcher"),
    (THREAD_START_INDEX, "RtlUserThreadStart"),
    (5, "RtlpQueryProcessDebugInformationRemote"),
    (7, LOADER_BLOCK),
    (8, "RtlpFreezeTimeBias"),
];
const THREAD_START_INDEX: usize = 4;

#[derive(Debug)]
pub(crate) struct Library {
    routines: [u32; ROUTINES.len()],
    load_library: u32,
    find_function: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Narrow {
    pub(crate) peb: u64,
    thread_start: u32,
    pub(crate) load_library: u32,
    pub(crate) find_function: u32,
}

impl Narrow {
    pub(crate) fn console(
        &self,
        read: impl Fn(u64) -> Result<u64, NtStatus>,
    ) -> Result<u64, NtStatus> {
        let block = read(self.peb + narrow_peb::PROCESS_PARAMETERS as u64)?;
        read(block + narrow_parameters::CONSOLE_HANDLE as u64)
    }
}

/// How wide the pointers are of what a program gives the kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Narrow,
    Wide,
}

impl Width {
    /// What the program of the process was made for.
    pub fn of_process() -> Self {
        match Process::current().narrow {
            Some(_) => Self::Narrow,
            None => Self::Wide,
        }
    }

    /// The pointer at `index` of an array.
    pub fn slot(self, array: u64, index: usize) -> u64 {
        let len = match self {
            Self::Narrow => size_of::<u32>(),
            Self::Wide => size_of::<u64>(),
        };
        array + (index * len) as u64
    }

    pub fn read(self, at: u64) -> Result<u64, NtStatus> {
        match self {
            Self::Narrow => User::<u32>::new(at).read().map(u64::from),
            Self::Wide => User::new(at).read(),
        }
    }

    /// Adds a pointer to the bytes of a structure.
    pub fn append(self, bytes: &mut Vec<u8>, pointer: u64) {
        match self {
            Self::Narrow => bytes.extend((pointer as u32).to_le_bytes()),
            Self::Wide => bytes.extend(pointer.to_le_bytes()),
        }
    }

    pub fn write(self, at: u64, pointer: u64) -> Result<(), NtStatus> {
        match self {
            Self::Narrow => User::new(at).write(pointer as u32),
            Self::Wide => User::new(at).write(pointer),
        }
    }
}

pub(crate) fn is_narrow(program: &LoadedImage) -> bool {
    program.machine_of_process() == Machine::X86
}

pub(crate) fn highest_address(program: &Headers) -> usize {
    const LARGE_ADDRESS_AWARE: u16 = 0x20;
    if program.characteristics & LARGE_ADDRESS_AWARE != 0 {
        0xfffe_ffff
    } else {
        0x7ffe_ffff
    }
}

impl Library {
    fn load(session: &Session) -> Result<&Self> {
        if let Some(known) = session.narrow_library.get() {
            return Ok(known);
        }
        let path = session.volume.resolve(NTDLL);
        let flat = read_flat(&*session.images.open(&path)?, &path)?;
        let unusable = |source| Error::Image {
            path: path.clone(),
            source,
        };
        let exports = flat.exports().map_err(unusable)?;
        let mut routines = [0; ROUTINES.len()];
        let find = |name: &'static str| {
            exports.find(name).map_err(unusable)?.ok_or(Error::Export {
                image: "ntdll.dll",
                name,
            })
        };
        for (address, (_, name)) in routines.iter_mut().zip(ROUTINES) {
            *address = find(name)?;
        }
        let library = Self {
            routines,
            load_library: find("LdrLoadDll")?,
            find_function: find("LdrGetProcedureAddress")?,
        };
        Ok(session.narrow_library.get_or_init(|| library))
    }
}

pub(crate) fn prepare(session: &Session, memory: &AddressSpace, peb: u64) -> Result<Narrow> {
    let library = Library::load(session)?;
    let image = session.images.open(&session.volume.resolve(NTDLL))?;
    let base = image.map(memory)?.start as u64;
    let block = session.dispatchers.loader_block;
    let routines = User::<u64>::new(block + loader_block::NARROW_ROUTINES as u64);
    routines.at(BASE_INDEX).write(base)?;
    for ((index, _), offset) in ROUTINES.iter().zip(library.routines) {
        routines.at(*index).write(base + u64::from(offset))?;
    }
    let start = ROUTINES
        .iter()
        .position(|(index, _)| *index == THREAD_START_INDEX);
    let start = start.map_or(0, |at| library.routines[at]);
    Ok(Narrow {
        peb: peb + PEB_OFFSET,
        thread_start: base as u32 + start,
        load_library: base as u32 + library.load_library,
        find_function: base as u32 + library.find_function,
    })
}

const SHARED_FIELDS: [(usize, usize, usize); 27] = [
    (peb::BIT_FIELD, narrow_peb::BIT_FIELD, 1),
    (peb::MUTANT, narrow_peb::MUTANT, 4),
    (peb::IMAGE_BASE, narrow_peb::IMAGE_BASE, 4),
    (peb::API_SET_MAP, narrow_peb::API_SET_MAP, 4),
    (peb::ANSI_CODE_PAGE_DATA, narrow_peb::ANSI_CODE_PAGE_DATA, 4),
    (peb::OEM_CODE_PAGE_DATA, narrow_peb::OEM_CODE_PAGE_DATA, 4),
    (peb::CASE_TABLE_DATA, narrow_peb::CASE_TABLE_DATA, 4),
    (peb::PROCESSOR_COUNT, narrow_peb::PROCESSOR_COUNT, 4),
    (
        peb::CRITICAL_SECTION_TIMEOUT,
        narrow_peb::CRITICAL_SECTION_TIMEOUT,
        8,
    ),
    (
        peb::HEAP_SEGMENT_RESERVE,
        narrow_peb::HEAP_SEGMENT_RESERVE,
        4,
    ),
    (peb::HEAP_SEGMENT_COMMIT, narrow_peb::HEAP_SEGMENT_COMMIT, 4),
    (
        peb::HEAP_DECOMMIT_TOTAL_FREE,
        narrow_peb::HEAP_DECOMMIT_TOTAL_FREE,
        4,
    ),
    (
        peb::HEAP_DECOMMIT_FREE_BLOCK,
        narrow_peb::HEAP_DECOMMIT_FREE_BLOCK,
        4,
    ),
    (peb::OS_MAJOR_VERSION, narrow_peb::OS_MAJOR_VERSION, 4),
    (peb::OS_MINOR_VERSION, narrow_peb::OS_MINOR_VERSION, 4),
    (peb::OS_BUILD, narrow_peb::OS_BUILD, 2),
    (peb::OS_PLATFORM, narrow_peb::OS_PLATFORM, 4),
    (peb::SUBSYSTEM, narrow_peb::SUBSYSTEM, 4),
    (
        peb::SUBSYSTEM_MAJOR_VERSION,
        narrow_peb::SUBSYSTEM_MAJOR_VERSION,
        4,
    ),
    (
        peb::SUBSYSTEM_MINOR_VERSION,
        narrow_peb::SUBSYSTEM_MINOR_VERSION,
        4,
    ),
    (peb::ACTIVE_AFFINITY, narrow_peb::ACTIVE_AFFINITY, 4),
    (peb::SESSION_ID, narrow_peb::SESSION_ID, 4),
    (
        peb::MINIMUM_STACK_COMMIT,
        narrow_peb::MINIMUM_STACK_COMMIT,
        4,
    ),
    (peb::ACTIVE_CODE_PAGE, narrow_peb::ACTIVE_CODE_PAGE, 2),
    (peb::OEM_CODE_PAGE, narrow_peb::OEM_CODE_PAGE, 2),
    (peb::HEAP_MAXIMUM_COUNT, narrow_peb::HEAP_MAXIMUM_COUNT, 4),
    (peb::USE_CASE_MAPPING, narrow_peb::ACTIVE_CODE_PAGE + 4, 2),
];

pub(crate) fn describe_process(memory: &AddressSpace, wide: u64) -> Result<(), NtStatus> {
    let narrow = wide + PEB_OFFSET;
    for (from, to, len) in SHARED_FIELDS {
        copy(wide + from as u64, narrow + to as u64, len)?;
    }
    let heaps_at = narrow_peb::LEN + 0x100;
    let heaps = narrow + heaps_at as u64;
    let count = (PAGE_SIZE - heaps_at) / size_of::<u32>();
    User::new(narrow + narrow_peb::HEAP_LIST as u64).write(heaps as u32)?;
    User::new(narrow + narrow_peb::HEAP_MAXIMUM_COUNT as u64).write(count as u32)?;
    let wide_parameters = User::<u64>::new(wide + peb::PROCESS_PARAMETERS as u64).read()?;
    let parameters = write_parameters(memory, wide_parameters)?;
    User::new(narrow + narrow_peb::PROCESS_PARAMETERS as u64).write(parameters)
}

fn copy(from: u64, to: u64, len: usize) -> Result<(), NtStatus> {
    let bytes = User::<u8>::new(from).read_all(len)?;
    copy_out(to, &bytes)
}

fn write_parameters(memory: &AddressSpace, wide: u64) -> Result<u32, NtStatus> {
    const WINDOW_LEN: usize = 9 * 4;
    const CURRENT_DIRECTORY_CAPACITY: u16 = 0x208;
    const FIELDS: [(usize, usize, usize); 10] = [
        (parameters::FLAGS, narrow_parameters::FLAGS, 8),
        (
            parameters::CONSOLE_HANDLE,
            narrow_parameters::CONSOLE_HANDLE,
            4,
        ),
        (
            parameters::CONSOLE_FLAGS,
            narrow_parameters::CONSOLE_FLAGS,
            4,
        ),
        (
            parameters::STANDARD_INPUT,
            narrow_parameters::STANDARD_INPUT,
            4,
        ),
        (
            parameters::STANDARD_OUTPUT,
            narrow_parameters::STANDARD_OUTPUT,
            4,
        ),
        (
            parameters::STANDARD_ERROR,
            narrow_parameters::STANDARD_ERROR,
            4,
        ),
        (parameters::WINDOW, narrow_parameters::WINDOW, WINDOW_LEN),
        (
            parameters::ENVIRONMENT_SIZE,
            narrow_parameters::ENVIRONMENT_SIZE,
            4,
        ),
        (
            parameters::PROCESS_GROUP_ID,
            narrow_parameters::PROCESS_GROUP_ID,
            4,
        ),
        (
            parameters::LOADER_THREADS,
            narrow_parameters::LOADER_THREADS,
            4,
        ),
    ];
    const TEXTS: [(usize, usize); 8] = [
        (
            parameters::CURRENT_DIRECTORY,
            narrow_parameters::CURRENT_DIRECTORY,
        ),
        (parameters::DLL_PATH, narrow_parameters::DLL_PATH),
        (parameters::IMAGE_PATH, narrow_parameters::IMAGE_PATH),
        (parameters::COMMAND_LINE, narrow_parameters::COMMAND_LINE),
        (parameters::WINDOW_TITLE, narrow_parameters::WINDOW_TITLE),
        (parameters::DESKTOP, narrow_parameters::DESKTOP),
        (parameters::SHELL, narrow_parameters::SHELL),
        (parameters::RUNTIME_DATA, narrow_parameters::RUNTIME_DATA),
    ];
    let word = |at: usize| User::<u64>::new(wide + at as u64).read();
    let mut texts = Vec::new();
    let mut placed = Vec::new();
    for (from, to) in TEXTS {
        let sizes = word(from)?;
        let [len, capacity] = [sizes as u16, (sizes >> 16) as u16];
        let text = User::<u8>::new(word(from + 8)?).read_all(len.into())?;
        let capacity = if from == parameters::CURRENT_DIRECTORY {
            capacity.max(CURRENT_DIRECTORY_CAPACITY)
        } else {
            capacity
        };
        placed.push((to, len, capacity, texts.len()));
        texts.extend(text);
        texts.resize(texts.len() + usize::from(capacity - len), 0);
    }
    let environment_len = word(parameters::ENVIRONMENT_SIZE)? as usize;
    let environment = User::<u8>::new(word(parameters::ENVIRONMENT)?).read_all(environment_len)?;
    let len = narrow_parameters::LEN + texts.len();
    let environment_at = len.next_multiple_of(16);
    let base = memory
        .allocate(
            environment_at + environment_len,
            crate::memory::Placement::ANYWHERE,
            Protect::READ_WRITE,
        )?
        .start as u64;
    let at = |offset: usize| base + offset as u64;
    for (from, to, len) in FIELDS {
        copy(wide + from as u64, at(to), len)?;
    }
    copy_out(at(narrow_parameters::LEN), &texts)?;
    copy_out(at(environment_at), &environment)?;
    User::new(at(narrow_parameters::ENVIRONMENT)).write(at(environment_at) as u32)?;
    User::new(at(narrow_parameters::MAXIMUM_LENGTH)).write([len as u32; 2])?;
    for (field, len, capacity, offset) in placed {
        User::new(at(field)).write([len, capacity])?;
        let buffer = at(narrow_parameters::LEN + offset) as u32;
        User::new(at(field) + 4).write(buffer)?;
    }
    Ok(base as u32)
}

pub(crate) fn describe_thread(
    narrow: Narrow,
    wide: u64,
    stack: &Stack,
    client: ClientId,
) -> Result<(), NtStatus> {
    const LAST_EXCEPTION: u32 = u32::MAX;
    const OFFSET: u64 = 2 * PAGE_SIZE as u64;
    let base = wide + OFFSET;
    let field = |offset: usize, value: u32| User::new(base + offset as u64).write(value);
    field(narrow_teb::EXCEPTION_LIST, LAST_EXCEPTION)?;
    field(narrow_teb::STACK_BASE, stack.base as u32)?;
    field(narrow_teb::STACK_LIMIT, stack.limit as u32)?;
    field(narrow_teb::DEALLOCATION_STACK, stack.allocation as u32)?;
    field(narrow_teb::SELF, base as u32)?;
    field(narrow_teb::PEB, narrow.peb as u32)?;
    for at in [narrow_teb::CLIENT_ID, narrow_teb::REAL_CLIENT_ID] {
        field(at, client.process as u32)?;
        field(at + 4, client.thread as u32)?;
    }
    let capacity = u32::from(teb::STATIC_UNICODE_BUFFER_LEN) << 16;
    field(narrow_teb::STATIC_UNICODE_STRING, capacity)?;
    field(
        narrow_teb::STATIC_UNICODE_STRING + 4,
        base as u32 + narrow_teb::STATIC_UNICODE_BUFFER as u32,
    )?;
    field(narrow_teb::WIDE_TEB, wide as u32)?;
    field(narrow_teb::WIDE_OFFSET, (OFFSET as u32).wrapping_neg())?;
    User::new(wide + teb::NARROW_OFFSET as u64).write(OFFSET as u32)?;
    User::new(wide + teb::EXCEPTION_LIST as u64).write(base)
}

pub(crate) fn zero_slot(wide: u64, slot: u32) -> Result<(), NtStatus> {
    let block = thread_block(wide);
    if slot < teb::TLS_SLOT_COUNT {
        let slots = User::<u32>::new(block + narrow_teb::TLS_SLOTS as u64);
        return slots.at(slot as usize).write(0);
    }
    let slots = User::<u32>::new(block + narrow_teb::TLS_EXPANSION as u64).read()?;
    match User::<u32>::new(slots.into()).given() {
        Some(slots) => slots.at((slot - teb::TLS_SLOT_COUNT) as usize).write(0),
        None => Ok(()),
    }
}

pub(crate) fn thread_block(wide: u64) -> u64 {
    wide + 2 * PAGE_SIZE as u64
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Registers {
    flags: u32,
    debug: [u32; 6],
    floating: [u32; 28],
    segments: [u32; 4],
    integers: [u32; 6],
    control: [u32; 6],
    extended: [u32; 128],
}

unsafe impl Plain for Registers {}

const _: () = assert!(size_of::<Registers>() == CONTEXT_LEN as usize);

const REGISTERS_SLOT: usize = 1;
const CONTEXT_AT: u64 = 4;
const CONTEXT_LEN: u32 = 0x2cc;
const HAS_VECTORS: u32 = 0x1_0040;

impl Registers {
    fn copy(&mut self, from: &Self, flags: u32) {
        let has = |part: u32| flags & part != 0;
        if has(1) {
            self.control = from.control;
        }
        if has(2) {
            self.integers = from.integers;
        }
        if has(4) {
            self.segments = from.segments;
        }
        if has(8) {
            self.floating = from.floating;
        }
        if has(0x10) {
            self.debug = from.debug;
        }
        if has(0x20) {
            self.extended = from.extended;
        }
    }

    fn take(&mut self, held: &Context) {
        let registers = [held.rdi, held.rsi, held.rbx, held.rdx, held.rcx, held.rax];
        self.integers = registers.map(|register| register as u32);
        self.control = [
            held.rbp as u32,
            held.rip as u32,
            held.cs.into(),
            held.eflags,
            held.rsp as u32,
            held.ss.into(),
        ];
        self.debug = held.debug.map(|register| register as u32);
        self.floating = held.floating.to_saved();
        self.extended = unsafe { std::mem::transmute::<FloatingState, [u32; 128]>(held.floating) };
    }

    fn give(&self, held: &mut Context) {
        let [rdi, rsi, rbx, rdx, rcx, rax] = self.integers.map(u64::from);
        let [rbp, rip, _, eflags, rsp, _] = self.control;
        (held.rdi, held.rsi, held.rbx) = (rdi, rsi, rbx);
        (held.rdx, held.rcx, held.rax) = (rdx, rcx, rax);
        (held.rbp, held.rip, held.rsp) = (rbp.into(), rip.into(), rsp.into());
        held.eflags = eflags;
        held.debug = self.debug.map(u64::from);
        held.floating = unsafe { std::mem::transmute::<[u32; 128], FloatingState>(self.extended) };
        held.floating.load_saved(&self.floating);
        held.mxcsr = held.floating.mxcsr;
    }
}

fn kept_registers(thread: &Thread) -> Result<(Arc<Process>, u64), NtStatus> {
    let process = Session::current()
        .process(thread.client.process as u32)
        .ok_or(NtStatus::INVALID_CID)?;
    process.narrow.ok_or(NtStatus::INVALID_PARAMETER)?;
    let slot = thread.teb + (teb::TLS_SLOTS + REGISTERS_SLOT * 8) as u64;
    let mut at = [0; 8];
    copy_from(&process, slot, &mut at)?;
    Ok((process, u64::from_le_bytes(at)))
}

fn read_kept(process: &Process, at: u64) -> Result<Registers, NtStatus> {
    let mut bytes = [0; size_of::<Registers>()];
    copy_from(process, at + CONTEXT_AT, &mut bytes)?;
    Ok(unsafe { std::mem::transmute::<[u8; size_of::<Registers>()], Registers>(bytes) })
}

fn is_in_narrow_code(held: &Context) -> bool {
    held.cs == Context::NARROW_CODE_SELECTOR
}

pub(crate) fn translated_caller(held: &Context) -> Option<Context> {
    if is_in_narrow_code(held) {
        return None;
    }
    let thread = Process::current()
        .threads
        .get(crate::thread::current_thread_id())?;
    let (process, at) = kept_registers(&thread).ok()?;
    let registers = read_kept(&process, at).ok()?;
    let mut caller = Context::starting_at(0, 0);
    registers.give(&mut caller);
    Some(caller)
}

pub(crate) fn read_registers(thread: &Thread, to: User<Registers>) -> Result<(), NtStatus> {
    let mut answer = to.read()?;
    let (process, at) = kept_registers(thread)?;
    let mut registers = read_kept(&process, at)?;
    let mut vectors = Vectors::INITIAL;
    let _ = thread.with_context(false, |held, held_vectors| {
        if is_in_narrow_code(held) {
            registers.take(held);
            vectors = held_vectors.map_or(vectors, |held| *held);
        }
    });
    if answer.flags & HAS_VECTORS == HAS_VECTORS {
        vectors.put_at(to.cast::<u8>().byte_offset(CONTEXT_LEN as usize))?;
    }
    answer.copy(&registers, answer.flags);
    to.write(answer)
}

pub(crate) fn write_registers(thread: &Thread, from: User<Registers>) -> Result<(), NtStatus> {
    const LOADS_ALL: u8 = 1;
    let wanted = from.read()?;
    let (process, at) = kept_registers(thread)?;
    let mut registers = read_kept(&process, at)?;
    let is_held = thread.with_context(true, |held, _| {
        let is_narrow = is_in_narrow_code(held);
        if is_narrow {
            registers.take(held);
            registers.copy(&wanted, wanted.flags);
            registers.give(held);
        }
        is_narrow
    });
    registers.copy(&wanted, wanted.flags);
    let bytes = unsafe {
        std::slice::from_raw_parts((&raw const registers).cast::<u8>(), size_of::<Registers>())
    };
    process.write_memory(at + CONTEXT_AT, bytes)?;
    if is_held != Ok(true) {
        let mut flags = [0];
        copy_from(&process, at, &mut flags)?;
        process.write_memory(at, &[flags[0] | LOADS_ALL])?;
    }
    Ok(())
}

pub(crate) fn write_first_registers(
    narrow: Narrow,
    wide: u64,
    at: u64,
    stack: &Stack,
    [routine, argument]: [u64; 2],
) -> Result<(), NtStatus> {
    const EXTENDED_LEN: u32 = 0x18;
    const ALL: u32 = 0x1_003f;
    const AREA_ALIGNMENT: u64 = 64;
    const TEB_SELECTOR: u32 = 0x53;
    const EMPTY_TAGS: u32 = 0xffff;
    const FLOATING_AT: usize = 0xcc;
    const FIRST_FRAME_LEN: u32 = 0x10;
    let machine = u32::from(Machine::X86.code()) << 16;
    User::new(at).write(machine)?;
    let context = at + CONTEXT_AT;
    let data = u32::from(Context::DATA_SELECTOR);
    let floating = FloatingState::INITIAL;
    let vectors = Vectors::first();
    for (offset, value) in [
        (
            0x00,
            if vectors.is_empty() {
                ALL
            } else {
                ALL | HAS_VECTORS
            },
        ),
        (0x1c, floating.control.into()),
        (0x24, EMPTY_TAGS),
        (0x8c, data),
        (0x90, TEB_SELECTOR),
        (0x94, data),
        (0x98, data),
        (0xa4, argument as u32),
        (0xb0, routine as u32),
        (0xb8, narrow.thread_start),
        (0xbc, Context::NARROW_CODE_SELECTOR.into()),
        (0xc0, Context::INITIAL_EFLAGS),
        (0xc4, stack.base as u32 - FIRST_FRAME_LEN),
        (0xc8, data),
        (FLOATING_AT, floating.control.into()),
        (FLOATING_AT + 0x18, floating.mxcsr),
    ] {
        User::new(context + offset as u64).write(value)?;
    }
    let before = CONTEXT_LEN.wrapping_neg();
    let extent_at = context + u64::from(CONTEXT_LEN);
    let area = (extent_at + u64::from(EXTENDED_LEN)).next_multiple_of(AREA_ALIGNMENT);
    User::<u8>::new(area).write_all(vectors)?;
    let (offset, len) = ((area - extent_at) as u32, vectors.len() as u32);
    let extent = [
        before,
        CONTEXT_LEN + offset + len,
        before,
        CONTEXT_LEN,
        offset,
        len,
    ];
    User::new(extent_at).write(extent)?;
    let slots = User::<u64>::new(wide + teb::TLS_SLOTS as u64);
    slots.at(REGISTERS_SLOT).write(at)
}
