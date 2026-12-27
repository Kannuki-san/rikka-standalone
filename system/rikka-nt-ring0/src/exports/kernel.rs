use core::hint::spin_loop;
use core::ptr;
use core::slice;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::deferred::{self, Call};
use crate::dispatcher::{self, Header, Mutant, Semaphore, Timer, WaitBlock, kind};
use crate::level::{self, DISPATCH, Level};
use crate::panic::stop;
use crate::status::SUCCESS;
use crate::thread::{self, Thread};
use crate::{processor, time};

const WAITS_FOR_ALL: u32 = 0;
const MAXIMUM_WAIT_OBJECTS_EXCEEDED: u64 = 0xc;
const MOST_OBJECTS: u32 = 64;
const COUNTER_FREQUENCY: i64 = 10_000_000;
const TICKS_PER_MICROSECOND: u64 = 10;

fn raise_status(status: u32) -> ! {
    const KMODE_EXCEPTION_NOT_HANDLED: u64 = 0x1e;
    stop(KMODE_EXCEPTION_NOT_HANDLED, [status.into(), 0, 0, 0]);
}

pub(super) unsafe extern "win64" fn current_level() -> Level {
    level::current()
}

pub(super) unsafe extern "win64" fn raise_level(to: Level) -> Level {
    level::raise(to)
}

pub(super) unsafe extern "win64" fn lower_level(to: Level) {
    unsafe { level::lower(to) };
}

pub(super) unsafe extern "win64" fn current_thread() -> *mut Thread {
    Thread::current()
}

pub(super) unsafe extern "win64" fn processor_count(active: *mut u64) -> u32 {
    let count = processor::online();
    if let Some(active) = unsafe { active.as_mut() } {
        *active = processor::all_mask();
    }
    count
}

pub(super) unsafe extern "win64" fn begin_lock(lock: *mut u64) {
    unsafe { lock.write(0) };
}

pub(super) unsafe extern "win64" fn acquire_lock(lock: *const AtomicU64) {
    let lock = unsafe { &*lock };
    while lock.swap(1, Ordering::Acquire) != 0 {
        while lock.load(Ordering::Relaxed) != 0 {
            spin_loop();
        }
    }
}

pub(super) unsafe extern "win64" fn release_lock(lock: *const AtomicU64) {
    unsafe { (*lock).store(0, Ordering::Release) };
}

pub(super) unsafe extern "win64" fn raise_and_acquire_lock(lock: *const AtomicU64) -> Level {
    let before = level::raise(DISPATCH);
    unsafe { acquire_lock(lock) };
    before
}

pub(super) unsafe extern "win64" fn release_lock_and_lower(lock: *const AtomicU64, to: Level) {
    unsafe {
        release_lock(lock);
        level::lower(to);
    }
}

pub(super) unsafe extern "win64" fn begin_event(event: *mut Header, kind: u32, is_set: u8) {
    unsafe { Header::begin(event, kind as u8, i32::from(is_set != 0)) };
}

pub(super) unsafe extern "win64" fn set_event(event: *mut Header, _boost: i32, _waits: u8) -> i32 {
    unsafe { dispatcher::set_signal(event, 1) }
}

pub(super) unsafe extern "win64" fn reset_event(event: *mut Header) -> i32 {
    unsafe { dispatcher::set_signal(event, 0) }
}

pub(super) unsafe extern "win64" fn pulse_event(
    event: *mut Header,
    _boost: i32,
    _waits: u8,
) -> i32 {
    unsafe { dispatcher::pulse_signal(event) }
}

pub(super) unsafe extern "win64" fn clear_event(event: *mut Header) {
    unsafe { dispatcher::set_signal(event, 0) };
}

pub(super) unsafe extern "win64" fn read_signal(object: *const Header) -> i32 {
    unsafe { Header::signal(object) }
}

pub(super) unsafe extern "win64" fn begin_mutex(mutex: *mut Mutant, _level: u32) {
    unsafe { Mutant::begin(mutex) };
}

pub(super) unsafe extern "win64" fn begin_mutant(mutant: *mut Mutant, is_owned: u8) {
    unsafe { Mutant::begin_plain(mutant, is_owned != 0) };
}

pub(super) unsafe extern "win64" fn release_mutex(mutex: *mut Mutant, _waits: u8) -> i32 {
    unsafe { Mutant::release(mutex) }
        .map(|before| before - 1)
        .unwrap_or_else(|status| raise_status(status))
}

pub(super) unsafe extern "win64" fn release_mutant(
    mutant: *mut Mutant,
    _increment: i32,
    _is_abandoned: u8,
    _waits: u8,
) -> i32 {
    unsafe { release_mutex(mutant, 0) }
}

pub(super) unsafe extern "win64" fn begin_semaphore(
    semaphore: *mut Semaphore,
    count: i32,
    limit: i32,
) {
    unsafe { Semaphore::begin(semaphore, count, limit) };
}

pub(super) unsafe extern "win64" fn release_semaphore(
    semaphore: *mut Semaphore,
    _boost: i32,
    count: i32,
    _waits: u8,
) -> i32 {
    unsafe { Semaphore::release(semaphore, count) }.unwrap_or_else(|status| raise_status(status))
}

unsafe fn due(timeout: *const i64) -> Option<u64> {
    let timeout = unsafe { timeout.as_ref() }?;
    Some(if *timeout == 0 {
        0
    } else {
        time::due(*timeout)
    })
}

pub(super) unsafe extern "win64" fn wait_for_one(
    object: *mut Header,
    _reason: u32,
    _mode: u8,
    _alertable: u8,
    timeout: *const i64,
) -> u32 {
    unsafe { dispatcher::wait(&[object], false, ptr::null_mut(), due(timeout)) }
}

pub(super) unsafe extern "win64" fn wait_for_many(
    count: u32,
    objects: *const *mut Header,
    kind: u32,
    _reason: u32,
    _mode: u8,
    _alertable: u8,
    timeout: *const i64,
    blocks: *mut WaitBlock,
) -> u32 {
    let most = if blocks.is_null() {
        thread::OWN_BLOCKS as u32 - 1
    } else {
        MOST_OBJECTS
    };
    if count > most {
        stop(MAXIMUM_WAIT_OBJECTS_EXCEEDED, [0; 4]);
    }
    unsafe {
        let objects = slice::from_raw_parts(objects, count as usize);
        dispatcher::wait(objects, kind == WAITS_FOR_ALL, blocks, due(timeout))
    }
}

pub(super) unsafe extern "win64" fn delay(_mode: u8, _alertable: u8, time: *const i64) -> u32 {
    unsafe { dispatcher::wait(&[], false, ptr::null_mut(), due(time)) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn begin_timer(timer: *mut Timer) {
    unsafe { Timer::begin(timer, kind::NOTIFICATION_TIMER) };
}

pub(super) unsafe extern "win64" fn begin_timer_of_kind(timer: *mut Timer, kind: u32) {
    unsafe { Timer::begin(timer, kind::NOTIFICATION_TIMER + kind as u8) };
}

pub(super) unsafe extern "win64" fn set_timer(timer: *mut Timer, at: i64, call: *mut Call) -> u8 {
    unsafe { dispatcher::set_timer(timer, time::due(at), 0, call) }.into()
}

pub(super) unsafe extern "win64" fn set_repeating_timer(
    timer: *mut Timer,
    at: i64,
    period: i32,
    call: *mut Call,
) -> u8 {
    unsafe { dispatcher::set_timer(timer, time::due(at), period.max(0) as u32, call) }.into()
}

pub(super) unsafe extern "win64" fn cancel_timer(timer: *mut Timer) -> u8 {
    unsafe { dispatcher::cancel_timer(timer) }.into()
}

pub(super) unsafe extern "win64" fn begin_deferred_call(
    call: *mut Call,
    routine: deferred::Routine,
    context: *mut u8,
) {
    unsafe { Call::begin(call, routine, context) };
}

pub(super) unsafe extern "win64" fn queue_deferred_call(
    call: *mut Call,
    first: u64,
    second: u64,
) -> u8 {
    unsafe { deferred::queue(call, first, second) }.into()
}

pub(super) unsafe extern "win64" fn performance_counter(frequency: *mut i64) -> i64 {
    if let Some(frequency) = unsafe { frequency.as_mut() } {
        *frequency = COUNTER_FREQUENCY;
    }
    time::interrupt_time() as i64
}

pub(super) unsafe extern "win64" fn time_increment() -> u32 {
    time::TICK as u32
}

pub(super) unsafe extern "win64" fn stall(microseconds: u32) {
    let end = time::interrupt_time() + u64::from(microseconds) * TICKS_PER_MICROSECOND;
    while time::interrupt_time() < end {
        spin_loop();
    }
}

pub(super) unsafe extern "win64" fn end_thread(status: u32) -> u32 {
    thread::exit(status)
}

pub(super) unsafe extern "win64" fn set_affinity(affinity: u64) -> u64 {
    dispatcher::set_affinity(affinity & processor::all_mask())
}

pub(super) unsafe extern "win64" fn set_affinity_of(thread: *mut Thread, affinity: u64) -> u64 {
    let all = processor::all_mask();
    match affinity & all {
        0 => 0,
        wanted => unsafe { dispatcher::set_affinity_of(thread, wanted) & all },
    }
}

pub(super) unsafe extern "win64" fn revert_affinity() {
    dispatcher::set_affinity(thread::ANYWHERE);
}

pub(super) unsafe extern "win64" fn restore_affinity(affinity: u64) {
    dispatcher::set_affinity(if affinity == 0 {
        thread::ANYWHERE
    } else {
        affinity
    });
}

pub(super) unsafe extern "win64" fn set_target(call: *mut Call, processor: i8) {
    unsafe { Call::set_target(call, processor as u16) };
}

pub(super) unsafe extern "win64" fn set_importance(call: *mut Call, importance: u32) {
    unsafe { Call::set_importance(call, importance as u8) };
}

pub(super) unsafe extern "win64" fn set_priority(thread: *mut Thread, priority: i32) -> i32 {
    unsafe { dispatcher::set_priority(thread, priority.clamp(1, 31) as i8) }.into()
}
