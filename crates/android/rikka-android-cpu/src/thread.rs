use std::arch::asm;
use std::io;
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::thread::Builder;

use crate::raw;

pub(crate) const SLOT: usize = 80;

const TWIN_NAME: &str = "rikka-twin";
const USHER_NAME: &str = "rikka-usher";
const TWIN_STACK: usize = 8 << 20;
const TWIN_ROOM: u64 = 64 << 10;

const IDLE: u32 = 0;
const ASKED: u32 = 1;
const HEARD: u32 = 2;
const ANSWERED: u32 = 3;

#[repr(C)]
#[derive(Debug)]
pub(crate) struct Thread {
    pub(crate) guest_base: u64,
    pub(crate) host_base: u64,
    pub(crate) guest_stack: u64,
    pub(crate) host_stack: u64,
    pub(crate) is_found: u64,
    is_released: AtomicU32,
    number: *mut i32,
    own_number: i32,
}

static IS_BUSY: AtomicU32 = AtomicU32::new(0);
static STATE: AtomicU32 = AtomicU32::new(IDLE);
static GUEST_BASE: AtomicU64 = AtomicU64::new(0);
static ANSWER: AtomicPtr<Thread> = AtomicPtr::new(ptr::null_mut());

static KEYS: OnceLock<Keys> = OnceLock::new();
static ENDING: OnceLock<extern "C" fn()> = OnceLock::new();

#[derive(Debug)]
pub(crate) struct Keys {
    pub(crate) ending: u32,
    pub(crate) release: u32,
    pub(crate) set_specific: u64,
}

/// Has a function called on each thread of the program that has called the
/// host, just before it ends. Only the first one asked for is.
pub fn on_thread_end(function: extern "C" fn()) {
    ENDING.set(function).ok();
}

pub(crate) extern "C" fn end(_: *mut Thread) {
    if let Some(function) = ENDING.get() {
        function();
    }
}

pub(crate) fn release_with(keys: Keys) {
    KEYS.set(keys).ok();
}

impl Thread {
    pub(crate) fn new(host_base: u64, host_stack: u64) -> Self {
        let own_number = raw::thread_number();
        Self {
            guest_base: 0,
            host_base,
            guest_stack: 0,
            host_stack: host_stack & !15,
            is_found: 0,
            is_released: AtomicU32::new(0),
            number: number_place(host_base, own_number),
            own_number,
        }
    }

    pub(crate) fn current() -> *mut Self {
        let thread;
        unsafe {
            asm!(
                "mov {}, fs:[{}]",
                out(reg) thread,
                const SLOT,
                options(nostack, readonly, preserves_flags),
            );
        }
        thread
    }

    unsafe fn go_by(thread: *mut Self, number: i32) {
        unsafe {
            let place = (*thread).number;
            if !place.is_null() {
                place.write_volatile(number);
            }
        }
    }

    pub(crate) unsafe fn make_current(thread: *mut Self) {
        unsafe {
            asm!(
                "mov fs:[{}], {}",
                const SLOT,
                in(reg) thread,
                options(nostack, preserves_flags),
            );
        }
    }
}

fn number_place(base: u64, number: i32) -> *mut i32 {
    const DESCRIPTION_LEN: usize = 1024;
    let words = base as *mut i32;
    (0..DESCRIPTION_LEN / size_of::<i32>())
        .map(|index| words.wrapping_add(index))
        .find(|word| unsafe { word.read() } == number)
        .unwrap_or(ptr::null_mut())
}

fn wait_for(wanted: u32) {
    loop {
        match STATE.load(Ordering::Acquire) {
            state if state == wanted => return,
            state => raw::wait(&STATE, state),
        }
    }
}

pub(crate) fn start_usher() -> io::Result<()> {
    Builder::new().name(USHER_NAME.to_owned()).spawn(|| {
        loop {
            wait_for(ASKED);
            STATE.store(HEARD, Ordering::Relaxed);
            let guest_base = GUEST_BASE.load(Ordering::Relaxed);
            let twin = Builder::new()
                .name(TWIN_NAME.to_owned())
                .stack_size(TWIN_STACK)
                .spawn(move || be_twin(guest_base));
            if twin.is_err() {
                answer(ptr::null_mut());
            }
        }
    })?;
    Ok(())
}

fn be_twin(guest_base: u64) {
    let place = 0_u64;
    let stack = (&raw const place) as u64 - TWIN_ROOM;
    let mut thread = Thread::new(raw::thread_base(), stack);
    thread.guest_base = guest_base;
    let thread = &raw mut thread;
    unsafe { Thread::make_current(thread) };
    answer(thread);
    let is_released = unsafe { &(*thread).is_released };
    while is_released.load(Ordering::Acquire) == 0 {
        raw::wait(is_released, 0);
    }
}

fn answer(thread: *mut Thread) {
    ANSWER.store(thread, Ordering::Relaxed);
    STATE.store(ANSWERED, Ordering::Release);
    raw::wake(&STATE);
}

pub(crate) unsafe extern "sysv64" fn attach() -> *mut Thread {
    while IS_BUSY.swap(1, Ordering::Acquire) != 0 {
        raw::wait(&IS_BUSY, 1);
    }
    GUEST_BASE.store(raw::thread_base(), Ordering::Relaxed);
    STATE.store(ASKED, Ordering::Release);
    raw::wake(&STATE);
    wait_for(ANSWERED);
    let thread = ANSWER.load(Ordering::Relaxed);
    STATE.store(IDLE, Ordering::Release);
    IS_BUSY.store(0, Ordering::Release);
    raw::wake(&IS_BUSY);
    if !thread.is_null() {
        unsafe {
            Thread::go_by(thread, raw::thread_number());
            Thread::make_current(thread);
            if let Some(keys) = KEYS.get() {
                let set: extern "C" fn(u32, *mut Thread) -> i32 =
                    std::mem::transmute(keys.set_specific);
                set(keys.ending, thread);
                set(keys.release, thread);
            }
        }
    }
    thread
}

pub(crate) unsafe extern "sysv64" fn release(thread: *mut Thread) {
    unsafe {
        Thread::make_current(ptr::null_mut());
        Thread::go_by(thread, (*thread).own_number);
        let is_released = &raw const (*thread).is_released;
        (*is_released).store(1, Ordering::Release);
        raw::wake(is_released);
    }
}
