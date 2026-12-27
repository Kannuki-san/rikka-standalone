use core::slice;

use rikka_nt_executive::dump::{Crash, DUMP_LEN, Dump, MOST_STACK_LEN, PROCESS_LEN, THREAD_LEN};
use rikka_nt_executive::unwind::{Context, STACK};
use rikka_nt_ring0_abi::SHARED_PAGE;

use super::runtime;
use crate::level::{self, DISPATCH};
use crate::process::Process;
use crate::thread::Thread;
use crate::{debugger, module, processor, time};

unsafe fn stack_of(context: &Context, thread: *mut Thread) -> (u64, &'static [u8]) {
    let (low, high) = unsafe { Thread::stack(thread) };
    let top = Some(context.registers[STACK]).filter(|top| (low..high).contains(top));
    let top = top.unwrap_or(low);
    let len = ((high - top) as usize).min(MOST_STACK_LEN);
    (top, unsafe { slice::from_raw_parts(top as *const u8, len) })
}

pub(super) unsafe extern "win64" fn capture_state(
    context: *const Context,
    thread: *mut Thread,
    code: u32,
    first: u64,
    second: u64,
    third: u64,
    fourth: u64,
    to: *mut u8,
) -> u32 {
    const PRODUCT_AT: u64 = 0x264;
    const SUITES_AT: u64 = 0x2d0;
    if to.is_null() || context.is_null() {
        return 0;
    }
    let current = Thread::current();
    let thread = if thread.is_null() { current } else { thread };
    let shared = |at: u64| unsafe { ((SHARED_PAGE + at) as *const u32).read_volatile() };
    unsafe {
        let context = &context.read_unaligned();
        let process = (*thread).apc_state.process;
        let stack = (thread == current).then(|| stack_of(context, thread));
        let data = debugger::data();
        let crash = Crash {
            code,
            parameters: [first, second, third, fourth],
            context,
            build: runtime::build(),
            processor_count: processor::online(),
            tables: Process::tables(process),
            system_time: time::system_time(),
            interrupt_time: time::interrupt_time(),
            product: shared(PRODUCT_AT),
            suites: shared(SUITES_AT),
            debugger_data: (core::ptr::from_ref(data) as u64, data),
            control_block: processor::own_block(),
            process: slice::from_raw_parts(process.cast(), PROCESS_LEN),
            thread: slice::from_raw_parts(thread.cast(), THREAD_LEN),
            stack,
        };
        let mut dump = Dump::begin(&mut *to.cast(), &crash);
        if level::current() < DISPATCH {
            module::dump(&mut dump);
        }
    }
    DUMP_LEN as u32
}
