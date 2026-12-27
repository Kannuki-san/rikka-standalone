use core::arch::asm;
use core::mem::{offset_of, size_of};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering};

use rikka_nt_executive::dump::{ControlBlockShape, ControlRegionShape};
use rikka_nt_ring0_abi::{NUMBERED_LOCK_STEP, NUMBERED_LOCKS, PAGE_LEN};

use crate::cpu::{Uninterrupted, model_register, write_register};
use crate::deferred::Queue;
use crate::process::Process;
use crate::segments::Segments;
use crate::thread::{Thread, begin_idle};
use crate::{apic, space, time};

const CONTROL_LEN: usize = 0x180;
const CONTROL_BLOCK_LEN: usize = 0xc000;
const LOCKS_AT: usize = 0x6f0;
const MAJOR_VERSION: u16 = 1;
const MINOR_VERSION: u16 = 1;

#[derive(Debug)]
#[repr(C)]
struct ControlRegion {
    descriptors: u64,
    task: u64,
    user_stack: u64,
    this: *mut Processor,
    block: *mut ControlBlock,
    locks: u64,
    used: u64,
    gates: u64,
    unused: [u64; 2],
    level: u8,
    cache_ways: u8,
    old_number: u8,
    fill: u8,
    unused_words: [u32; 3],
    major: u16,
    minor: u16,
    stall_scale: u32,
    rest: [u64; (CONTROL_LEN - 0x68) / 8],
}

#[derive(Debug)]
#[repr(C)]
struct ControlBlock {
    floating_control: u32,
    old_number: u8,
    reserved: u8,
    interrupt_requested: u8,
    idle_halt: u8,
    current: *mut Thread,
    next: *mut Thread,
    idle: *mut Thread,
    nesting: u8,
    clock_owner: u8,
    pending_ticks: u16,
    number: u32,
    parts: [u64; (LOCKS_AT - 0x28) / 8],
    locks: [[u64; 2]; NUMBERED_LOCKS],
    rest: [u64; (CONTROL_BLOCK_LEN - LOCKS_AT) / 8 - 2 * NUMBERED_LOCKS],
}

#[repr(C)]
pub(crate) struct Processor {
    region: ControlRegion,
    block: ControlBlock,
    segments: Segments,
    deferred: Queue,
    alarm: u64,
    is_called: bool,
    runs_deferred: AtomicBool,
}

const _: () = {
    assert!(offset_of!(ControlRegion, gates) == 0x38);
    assert!(offset_of!(ControlRegion, level) == 0x50);
    assert!(offset_of!(ControlRegion, major) == 0x60);
    assert!(size_of::<ControlRegion>() == CONTROL_LEN);
    assert!(size_of::<ControlBlock>() == CONTROL_BLOCK_LEN);
    assert!(offset_of!(Processor, block.current) == 0x188);
    assert!(offset_of!(Processor, block.number) == 0x1a4);
    assert!(offset_of!(ControlRegion, locks) == 0x28);
    assert!(offset_of!(ControlBlock, locks) == LOCKS_AT);
};

const MOST: usize = 64;

static ONLINE: AtomicU32 = AtomicU32::new(0);
static PROCESSORS: [AtomicPtr<Processor>; MOST] = [const { AtomicPtr::new(ptr::null_mut()) }; MOST];
static BLOCKS: [AtomicPtr<ControlBlock>; MOST] = [const { AtomicPtr::new(ptr::null_mut()) }; MOST];

pub(crate) const IDLE_THREAD_AT: usize = offset_of!(ControlBlock, idle);

pub(crate) fn blocks() -> *const u8 {
    BLOCKS.as_ptr().cast()
}

pub(crate) fn shape() -> (ControlRegionShape, ControlBlockShape) {
    let region = ControlRegionShape {
        len: (CONTROL_LEN + CONTROL_BLOCK_LEN) as u16,
        this_at: offset_of!(ControlRegion, this) as u16,
        block_pointer_at: offset_of!(ControlRegion, block) as u16,
        block_at: offset_of!(Processor, block) as u16,
    };
    let block = ControlBlockShape {
        len: CONTROL_BLOCK_LEN as u16,
        current_thread_at: offset_of!(ControlBlock, current) as u16,
        number_at: offset_of!(ControlBlock, number) as u16,
        ..ControlBlockShape::default()
    };
    (region, block)
}

pub(crate) fn own_block() -> &'static [u8; CONTROL_BLOCK_LEN] {
    unsafe { &*(&raw const (*this()).block).cast() }
}

pub(crate) fn online() -> u32 {
    ONLINE.load(Ordering::Acquire)
}

pub(crate) fn all_mask() -> u64 {
    u64::MAX >> (u64::BITS - online())
}

pub(crate) fn is_among(affinity: u64) -> bool {
    affinity & 1 << number() != 0
}

pub(crate) fn number() -> u32 {
    let number: u32;
    unsafe {
        asm!(
            "mov {:e}, gs:[{}]",
            out(reg) number,
            const offset_of!(Processor, block.number),
            options(nostack, readonly, preserves_flags),
        );
    }
    number
}

pub(crate) fn begin(number: u32) {
    let pages = size_of::<Processor>().div_ceil(PAGE_LEN as usize);
    let place = space::take(pages, space::Rights::DATA).expect("memory for a processor");
    let this = place.as_ptr().cast::<Processor>();
    unsafe {
        ptr::write_bytes(place.as_ptr(), 0, pages * PAGE_LEN as usize);
        let region = &mut (*this).region;
        region.this = this;
        region.used = this as u64;
        region.block = &raw mut (*this).block;
        region.locks = (&raw const (*this).block.locks) as u64;
        fill_locks(this);
        region.old_number = number as u8;
        (region.major, region.minor) = (MAJOR_VERSION, MINOR_VERSION);
        (*this).block.number = number;
        (*this).block.old_number = number as u8;
        let segments = &mut (*this).segments;
        segments.load();
        region.descriptors = segments.descriptors();
        region.task = segments.task();
        region.gates = crate::traps::load();
        write_register(model_register::GS_BASE, this as u64);
        let idle = begin_idle();
        ((*this).block.idle, (*this).block.current) = (idle, idle);
        BLOCKS[number as usize].store(region.block, Ordering::Release);
        PROCESSORS[number as usize].store(this, Ordering::Release);
    }
}

static OWN_LOCKS: [[AtomicU64; 8]; NUMBERED_LOCKS] =
    [const { [const { AtomicU64::new(0) }; 8] }; NUMBERED_LOCKS];
static LOCKS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn numbered_lock(number: usize) -> *const AtomicU64 {
    const PLACES: [usize; NUMBERED_LOCKS] =
        [0, 1, 2, 3, 6, 5, 7, 8, 14, 9, 10, 11, 12, 13, 4, 15, 16];
    let place = PLACES[number % NUMBERED_LOCKS];
    match LOCKS.load(Ordering::Acquire) {
        0 => OWN_LOCKS[place].as_ptr(),
        first => (first + place as u64 * NUMBERED_LOCK_STEP) as *const AtomicU64,
    }
}

unsafe fn fill_locks(this: *mut Processor) {
    for number in 0..NUMBERED_LOCKS {
        unsafe { (*this).block.locks[number][1] = numbered_lock(number) as u64 };
    }
}

pub(crate) fn place_locks(first: u64) {
    LOCKS.store(first, Ordering::Release);
    for processor in all() {
        unsafe { fill_locks(processor) };
    }
}

pub(crate) fn join() {
    ONLINE.fetch_add(1, Ordering::AcqRel);
}

fn this() -> *mut Processor {
    let this;
    unsafe {
        asm!(
            "mov {}, gs:[{}]",
            out(reg) this,
            const offset_of!(ControlRegion, this),
            options(nostack, readonly, preserves_flags),
        );
    }
    this
}

pub(crate) fn current_thread() -> *mut Thread {
    let thread;
    unsafe {
        asm!(
            "mov {}, gs:[{}]",
            out(reg) thread,
            const offset_of!(Processor, block.current),
            options(nostack, readonly, preserves_flags),
        );
    }
    thread
}

pub(crate) unsafe fn set_current_thread(thread: *mut Thread) {
    unsafe { (*this()).block.current = thread };
}

pub(crate) fn idle_thread() -> *mut Thread {
    unsafe { (*this()).block.idle }
}

pub(crate) fn deferred_calls() -> *mut Queue {
    unsafe { &raw mut (*this()).deferred }
}

pub(crate) fn set_running_deferred_calls(runs: bool) {
    unsafe { (*this()).runs_deferred.store(runs, Ordering::Release) };
}

pub(crate) fn runs_deferred_calls() -> bool {
    unsafe { (*this()).runs_deferred.load(Ordering::Acquire) }
}

pub(crate) fn any_has_deferred_calls() -> bool {
    all().any(|processor| unsafe {
        (*processor).runs_deferred.load(Ordering::Acquire)
            || !Queue::is_empty(&raw const (*processor).deferred)
    })
}

pub(crate) fn ask_for_dispatch() {
    apic::interrupt_itself(apic::DISPATCH);
}

pub(crate) fn alarm(due: u64) {
    let _uninterrupted = Uninterrupted::begin();
    let this = this();
    unsafe {
        if (*this).alarm == 0 || due < (*this).alarm {
            (*this).alarm = due;
            apic::wake_at(time::counter_at(due));
        }
    }
}

pub(crate) fn on_clock() {
    unsafe { (*this()).alarm = 0 };
    ask_for_dispatch();
}

pub(crate) fn note_considered() {
    unsafe { (*this()).is_called = false };
}

pub(crate) unsafe fn adopt_idle_threads(process: *mut Process) {
    for processor in all() {
        unsafe {
            let idle = (*processor).block.idle;
            (*idle).process = process;
            (*idle).apc_state.process = process;
        }
    }
}

fn all() -> impl Iterator<Item = *mut Processor> {
    let processors = PROCESSORS.iter();
    processors
        .map(|processor| processor.load(Ordering::Acquire))
        .take_while(|processor| !processor.is_null())
}

unsafe fn is_free(processor: *mut Processor) -> bool {
    unsafe {
        let block = &(*processor).block;
        ptr::eq(block.current, block.idle) && !(*processor).is_called
    }
}

unsafe fn call(processor: *mut Processor) {
    unsafe {
        (*processor).is_called = true;
        if ptr::eq(processor, this()) {
            ask_for_dispatch();
        } else {
            apic::interrupt((*processor).block.number, apic::DISPATCH);
        }
    }
}

pub(crate) unsafe fn wake_idle() {
    unsafe {
        if let Some(free) = all().find(|&processor| is_free(processor)) {
            call(free);
        }
    }
}

pub(crate) unsafe fn wake_for(priority: i8, affinity: u64) {
    let suits =
        |processor: &*mut Processor| unsafe { affinity & 1 << (**processor).block.number != 0 };
    unsafe {
        let own = Some(this()).filter(suits).filter(|&own| is_free(own));
        let free = own.or_else(|| all().filter(suits).find(|&processor| is_free(processor)));
        if let Some(free) = free {
            return call(free);
        }
        let runs = |&processor: &*mut Processor| (*(*processor).block.current).priority();
        let least = all().filter(suits).min_by_key(runs);
        if let Some(least) = least.filter(|least| runs(least) < priority) {
            call(least);
        }
    }
}

pub(crate) static COUNT: AtomicU8 = AtomicU8::new(0);

pub(crate) fn note_count(count: u8) {
    COUNT.store(count, Ordering::Release);
}

pub(crate) fn deferred_calls_of(number: u32) -> Option<*mut Queue> {
    let processor = PROCESSORS.get(number as usize)?.load(Ordering::Acquire);
    (!processor.is_null()).then(|| unsafe { &raw mut (*processor).deferred })
}

pub(crate) fn ask_for_dispatch_on(number: u32) {
    apic::interrupt(number, apic::DISPATCH);
}
