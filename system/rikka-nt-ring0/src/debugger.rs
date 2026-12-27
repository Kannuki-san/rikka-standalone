use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use rikka_nt_executive::dump::{DebuggerData, Selectors};
use rikka_nt_ring0_abi::{KERNEL_BASE, selector};

use crate::process::Process;
use crate::thread::Thread;
use crate::{exports, module, process, processor, space, time, unloaded};

#[repr(C)]
struct PhysicalMemory {
    run_count: AtomicU64,
    page_count: AtomicU64,
    first_run: [AtomicU64; 2],
}

#[repr(transparent)]
struct Data(UnsafeCell<DebuggerData>);

unsafe impl Sync for Data {}

static DATA: Data = Data(UnsafeCell::new(DebuggerData::EMPTY));
static BUILD_NAME: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"), "\0");
static TIME_INCREMENT: u32 = time::TICK as u32;
static SERVICE_PACK: u32 = 0;
static MEMORY: PhysicalMemory = PhysicalMemory {
    run_count: AtomicU64::new(1),
    page_count: AtomicU64::new(0),
    first_run: [const { AtomicU64::new(0) }; 2],
};
static MEMORY_POINTER: AtomicPtr<PhysicalMemory> = AtomicPtr::new((&raw const MEMORY).cast_mut());

pub(crate) fn data() -> &'static DebuggerData {
    unsafe { &*DATA.0.get() }
}

pub(crate) fn begin() {
    let pages = space::frame_count();
    for place in [&MEMORY.page_count, &MEMORY.first_run[1]] {
        place.store(pages, Ordering::Release);
    }
    let at = DATA.0.get() as u64;
    let (unloaded, last_unloaded) = unloaded::places();
    let [highest, start, probe] = exports::address_limits();
    let (thread, thread_stack) = Thread::shape();
    let (control_region, control_block) = processor::shape();
    let mut data = DebuggerData::EMPTY;
    data.line = [at; 2];
    data.kernel_base = KERNEL_BASE;
    data.loaded_modules = (&raw const module::HEAD) as u64;
    data.active_processes = process::all() as u64;
    data.time_increment = (&raw const TIME_INCREMENT) as u64;
    data.crash_callbacks = exports::crash_callbacks() as u64;
    data.crash_data = exports::crash_data() as u64;
    data.highest_user_address = highest;
    data.system_range_start = start;
    data.user_probe_address = probe;
    data.build_name = BUILD_NAME.as_ptr() as u64;
    data.processors = processor::blocks() as u64;
    data.unloaded_modules = unloaded as u64;
    data.last_unloaded_module = last_unloaded as u64;
    data.service_pack = (&raw const SERVICE_PACK) as u64;
    data.physical_memory = (&raw const MEMORY_POINTER) as u64;
    data.thread = thread;
    data.process = Process::shape();
    data.control_block = control_block;
    data.thread_len = size_of::<Thread>() as u16;
    data.control_region = control_region;
    data.selectors = Selectors {
        kernel_code: selector::KERNEL_CODE,
        kernel_data: selector::KERNEL_DATA,
        user_code: selector::USER_CODE,
        user_data: selector::USER_DATA,
        task: selector::TASK,
        narrow_user_code: selector::NARROW_USER_CODE,
        ..Selectors::default()
    };
    data.thread_stack = thread_stack;
    data.idle_thread_at = processor::IDLE_THREAD_AT as u16;
    unsafe { DATA.0.get().write(data) };
}
