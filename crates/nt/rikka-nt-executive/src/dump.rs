use core::mem::{offset_of, size_of};
use core::slice;

use crate::unwind::Context;

/// Where a debugger finds what the kernel keeps, in the layout of
/// `KDDEBUGGER_DATA64`. What a kernel does not have is 0.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct DebuggerData {
    /// The list it is in, alone.
    pub line: [u64; 2],
    owner: u32,
    len: u32,
    pub kernel_base: u64,
    reserved_0: [u64; 5],
    pub loaded_modules: u64,
    pub active_processes: u64,
    reserved_1: [u64; 4],
    pub time_increment: u64,
    pub crash_callbacks: u64,
    pub crash_data: u64,
    reserved_2: [u64; 21],
    page_len: u64,
    reserved_3: [u64; 17],
    pub highest_user_address: u64,
    pub system_range_start: u64,
    pub user_probe_address: u64,
    reserved_4: [u64; 5],
    pub build_name: u64,
    reserved_5: u64,
    pub processors: u64,
    pub unloaded_modules: u64,
    pub last_unloaded_module: u64,
    reserved_6: [u64; 7],
    pub service_pack: u64,
    pub physical_memory: u64,
    reserved_7: [u64; 4],
    pub thread: ThreadShape,
    pub process: ProcessShape,
    pub control_block: ControlBlockShape,
    pub thread_len: u16,
    reserved_8: [u16; 15],
    pub control_region: ControlRegionShape,
    reserved_9: [u16; 6],
    pub selectors: Selectors,
    reserved_10: [u64; 7],
    pub thread_stack: ThreadStackShape,
    pub idle_thread_at: u16,
    reserved_11: [u16; 3],
    reserved_12: [u64; 9],
}

/// Where a thread keeps things.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ThreadShape {
    pub processor_at: u16,
    pub teb_at: u16,
    pub kernel_stack_at: u16,
    pub initial_stack_at: u16,
    pub apc_process_at: u16,
    pub state_at: u16,
    pub reserved: [u16; 2],
}

/// Where a process keeps things.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ProcessShape {
    pub len: u16,
    pub peb_at: u16,
    pub parent_at: u16,
    pub tables_at: u16,
}

/// Where the control block of a processor keeps things.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ControlBlockShape {
    pub len: u16,
    pub reserved_0: u16,
    pub current_thread_at: u16,
    pub reserved_1: [u16; 4],
    pub number_at: u16,
}

/// Where the control region of a processor keeps things.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ControlRegionShape {
    pub len: u16,
    pub this_at: u16,
    pub block_pointer_at: u16,
    pub block_at: u16,
}

/// The selectors of segments.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Selectors {
    pub kernel_code: u16,
    pub kernel_data: u16,
    pub control_region: u16,
    pub user_code: u16,
    pub user_data: u16,
    pub teb: u16,
    pub local: u16,
    pub task: u16,
    pub narrow_user_code: u16,
    pub narrow_teb: u16,
}

/// Where a thread keeps its stack.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct ThreadStackShape {
    pub limit_at: u32,
    pub base_at: u32,
    pub reserved: [u32; 2],
}

const _: () = {
    assert!(size_of::<DebuggerData>() == 0x3a0);
    assert!(offset_of!(DebuggerData, loaded_modules) == 0x48);
    assert!(offset_of!(DebuggerData, time_increment) == 0x78);
    assert!(offset_of!(DebuggerData, page_len) == 0x138);
    assert!(offset_of!(DebuggerData, highest_user_address) == 0x1c8);
    assert!(offset_of!(DebuggerData, build_name) == 0x208);
    assert!(offset_of!(DebuggerData, processors) == 0x218);
    assert!(offset_of!(DebuggerData, service_pack) == 0x268);
    assert!(offset_of!(DebuggerData, thread) == 0x298);
    assert!(offset_of!(DebuggerData, process) == 0x2a8);
    assert!(offset_of!(DebuggerData, control_block) == 0x2b0);
    assert!(offset_of!(DebuggerData, thread_len) == 0x2c0);
    assert!(offset_of!(DebuggerData, control_region) == 0x2e0);
    assert!(offset_of!(DebuggerData, selectors) == 0x2f4);
    assert!(offset_of!(DebuggerData, thread_stack) == 0x340);
    assert!(offset_of!(DebuggerData, idle_thread_at) == 0x350);
};

impl DebuggerData {
    /// A kernel that has nothing.
    pub const EMPTY: Self = Self {
        owner: u32::from_le_bytes(*b"KDBG"),
        len: size_of::<Self>() as u32,
        page_len: 0x1000,
        ..unsafe { core::mem::zeroed() }
    };

    fn bytes(&self) -> &[u8] {
        let start = core::ptr::from_ref(self).cast();
        unsafe { slice::from_raw_parts(start, size_of::<Self>()) }
    }
}

/// How much of the control block of a processor, of a process, of a thread and
/// of a stack a dump holds.
pub const CONTROL_BLOCK_LEN: usize = 0xcf00;
pub const PROCESS_LEN: usize = 0x840;
pub const THREAD_LEN: usize = 0x798;
pub const MOST_STACK_LEN: usize = 0x7fff;

/// What a dump tells of a stop.
#[derive(Clone, Copy, Debug)]
pub struct Crash<'a> {
    pub code: u32,
    pub parameters: [u64; 4],
    pub context: &'a Context,
    pub build: u32,
    pub processor_count: u32,
    /// The physical address of the tables of pages.
    pub tables: u64,
    pub system_time: u64,
    pub interrupt_time: u64,
    pub product: u32,
    pub suites: u32,
    /// The address of the data for debuggers and that data.
    pub debugger_data: (u64, &'a DebuggerData),
    /// The first bytes of the control block of the processor, of the process
    /// and of the thread, as many as [`CONTROL_BLOCK_LEN`], [`PROCESS_LEN`] and
    /// [`THREAD_LEN`].
    pub control_block: &'a [u8],
    pub process: &'a [u8],
    pub thread: &'a [u8],
    /// The address and the bytes of the stack from its top on.
    pub stack: Option<(u64, &'a [u8])>,
}

/// The length of a `KLDR_DATA_TABLE_ENTRY`.
pub const MODULE_ENTRY_LEN: usize = 0xa0;

/// A module as a dump tells of it.
#[derive(Clone, Copy, Debug)]
pub struct DumpedModule<'a> {
    /// The bytes of its `KLDR_DATA_TABLE_ENTRY`.
    pub entry: &'a [u8; MODULE_ENTRY_LEN],
    pub name: &'a [u16],
}

/// The length of a [`Dump`].
pub const DUMP_LEN: usize = 0x4_0000;

/// A small dump of the kernel, as Windows writes it when it stops.
#[derive(Debug)]
pub struct Dump<'a> {
    bytes: &'a mut [u8; DUMP_LEN],
    next: usize,
    parts: u32,
}

mod part {
    pub(super) const HEADER: u32 = 0x483;
    pub(super) const DEBUGGER_DATA: u32 = 0x4;
    pub(super) const CONTROL_BLOCK: u32 = 0x8;
    pub(super) const PROCESS: u32 = 0x10;
    pub(super) const STACK: u32 = 0x20;
    pub(super) const MODULES: u32 = 0x40;
}

const PARTS_AT: usize = 0x1038;
const TRIAGE_AT: usize = 0x2000;
const OPTIONS_AT: usize = TRIAGE_AT + 0x44;
const DEBUGGER_DATA_AT: usize = 0x2080;
const CONTROL_BLOCK_AT: usize = DEBUGGER_DATA_AT + size_of::<DebuggerData>();
const PROCESS_AT: usize = CONTROL_BLOCK_AT + CONTROL_BLOCK_LEN;
const THREAD_AT: usize = PROCESS_AT + PROCESS_LEN;
const STACK_AT: usize = THREAD_AT + THREAD_LEN;
const END_AT: usize = DUMP_LEN - size_of::<u32>();
const CONTEXT_AT: usize = 0x348;
const EXCEPTION_AT: usize = 0xf00;

impl<'a> Dump<'a> {
    /// Writes everything but the modules.
    pub fn begin(bytes: &'a mut [u8; DUMP_LEN], crash: &Crash<'_>) -> Self {
        let (header, rest) = bytes.split_at_mut(TRIAGE_AT);
        header.as_chunks_mut().0.fill(*b"PAGE");
        rest.fill(0);
        let mut dump = Self {
            bytes,
            next: STACK_AT,
            parts: part::HEADER,
        };
        dump.write_header(crash);
        dump.write_exception(crash.context);
        dump.write_triage(crash);
        dump
    }

    fn halves(&mut self, at: usize, values: &[u32]) {
        for (value, at) in values.iter().zip((at..).step_by(size_of::<u32>())) {
            self.put(at, &value.to_le_bytes());
        }
    }

    fn words(&mut self, at: usize, values: &[u64]) {
        for (value, at) in values.iter().zip((at..).step_by(size_of::<u64>())) {
            self.put(at, &value.to_le_bytes());
        }
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn write_header(&mut self, crash: &Crash<'_>) {
        const X86_64: u32 = 0x8664;
        const DATA_POINTER_AT: usize = 0x80;
        const IS_TRIAGE: u32 = 4;
        const NO_FRAMES: u64 = 0;
        let (data_at, data) = crash.debugger_data;
        self.put(4, b"DU64");
        self.halves(8, &[0xf, crash.build]);
        let lists = [data.loaded_modules, data.active_processes];
        self.words(0x10, &[crash.tables, NO_FRAMES, lists[0], lists[1]]);
        self.halves(0x30, &[X86_64, crash.processor_count, crash.code]);
        self.words(0x40, &crash.parameters);
        self.words(DATA_POINTER_AT, &[data_at]);
        let context = core::ptr::from_ref(crash.context).cast();
        let context = unsafe { slice::from_raw_parts(context, size_of::<Context>()) };
        self.put(CONTEXT_AT, context);
        self.halves(0xf98, &[IS_TRIAGE]);
        self.words(0xfa0, &[DUMP_LEN as u64, crash.system_time]);
        self.words(0x1030, &[crash.interrupt_time]);
        self.halves(PARTS_AT, &[self.parts]);
        self.halves(0x1040, &[crash.product, crash.suites]);
    }

    fn write_exception(&mut self, context: &Context) {
        const BREAKPOINT: u32 = 0x8000_0003;
        const CANNOT_CONTINUE: u32 = 1;
        self.halves(EXCEPTION_AT, &[BREAKPOINT, CANNOT_CONTINUE]);
        self.words(EXCEPTION_AT + 8, &[0, context.rip]);
        self.halves(EXCEPTION_AT + 0x18, &[0]);
    }

    fn add_part(&mut self, kind: u32) {
        self.parts |= kind;
        self.halves(PARTS_AT, &[self.parts]);
    }

    fn write_triage(&mut self, crash: &Crash<'_>) {
        const SERVICE_PACK: u32 = 0;
        let (_, data) = crash.debugger_data;
        let at = |place: usize| place as u32;
        let first = [
            SERVICE_PACK,
            at(DUMP_LEN),
            at(END_AT),
            at(CONTEXT_AT),
            at(EXCEPTION_AT),
        ];
        self.halves(TRIAGE_AT, &first);
        self.halves(
            TRIAGE_AT + 0x1c,
            &[at(CONTROL_BLOCK_AT), at(PROCESS_AT), at(THREAD_AT)],
        );
        let data_len = size_of::<DebuggerData>() as u32;
        self.halves(TRIAGE_AT + 0x70, &[at(DEBUGGER_DATA_AT), data_len]);
        self.put(DEBUGGER_DATA_AT, data.bytes());
        for (place, bytes, most) in [
            (CONTROL_BLOCK_AT, crash.control_block, CONTROL_BLOCK_LEN),
            (PROCESS_AT, crash.process, PROCESS_LEN),
            (THREAD_AT, crash.thread, THREAD_LEN),
        ] {
            self.put(place, &bytes[..bytes.len().min(most)]);
        }
        self.add_part(part::DEBUGGER_DATA | part::CONTROL_BLOCK | part::PROCESS);
        if let Some((top, stack)) = crash.stack {
            let stack = &stack[..stack.len().min(MOST_STACK_LEN)];
            self.put(STACK_AT, stack);
            self.halves(TRIAGE_AT + 0x28, &[at(STACK_AT), stack.len() as u32]);
            self.words(TRIAGE_AT + 0x48, &[top]);
            self.next += stack.len();
            self.add_part(part::STACK);
        }
        self.put(END_AT, b"TRGD");
    }

    /// Adds the modules, or notes that they do not fit.
    pub fn add_modules<'b>(&mut self, modules: impl Iterator<Item = DumpedModule<'b>> + Clone) {
        const RECORD_LEN: usize = 0x90;
        const LEN_AT: usize = 0x98;
        const TIME_AT: usize = 0x9c;
        const ALIGNMENT: usize = 8;
        const OVERFLOWED: u32 = 0x100;
        let text_len = |name: &[u16]| {
            let len = size_of::<u32>() + (name.len() + 1) * size_of::<u16>();
            len.next_multiple_of(ALIGNMENT)
        };
        let count = modules.clone().count();
        let records_at = self.next.next_multiple_of(ALIGNMENT);
        let texts_at = records_at + count * RECORD_LEN;
        let texts_len: usize = modules.clone().map(|module| text_len(module.name)).sum();
        if texts_at + texts_len > END_AT {
            self.halves(OPTIONS_AT, &[OVERFLOWED]);
            return;
        }
        let mut text_at = texts_at;
        for (module, at) in modules.zip((records_at..).step_by(RECORD_LEN)) {
            self.halves(at, &[text_at as u32]);
            self.put(at + 8, &module.entry[..RECORD_LEN - 8]);
            self.put(at + 0x48, &module.entry[LEN_AT..LEN_AT + 4]);
            self.put(at + 0x88, &module.entry[TIME_AT..TIME_AT + 4]);
            self.halves(text_at, &[module.name.len() as u32]);
            let letters = (text_at + size_of::<u32>()..).step_by(size_of::<u16>());
            for (letter, at) in module.name.iter().zip(letters) {
                self.put(at, &letter.to_le_bytes());
            }
            text_at += text_len(module.name);
        }
        let told = [records_at, count, texts_at, texts_len].map(|value| value as u32);
        self.halves(TRIAGE_AT + 0x30, &told);
        self.next = text_at;
        self.add_part(part::MODULES);
    }
}
