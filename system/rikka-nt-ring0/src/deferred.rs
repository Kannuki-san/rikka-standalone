use core::hint::spin_loop;
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use crate::cpu::Uninterrupted;
use crate::{dispatcher, processor, time};

const KIND: u8 = 0x13;
const MEDIUM_IMPORTANCE: u8 = 1;
const HIGH_IMPORTANCE: u8 = 2;

pub(crate) type Routine = unsafe extern "win64" fn(*mut Call, *mut u8, u64, u64);

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Call {
    kind: u8,
    importance: u8,
    number: u16,
    reserved: u32,
    next: *mut Call,
    history: u64,
    routine: Option<Routine>,
    context: *mut u8,
    arguments: [u64; 2],
    queued_at: AtomicPtr<Queue>,
}

const _: () = assert!(size_of::<Call>() == 0x40);

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Queue {
    first: *mut Call,
    last: *mut Call,
    is_held: AtomicBool,
}

struct Held<'a> {
    is_held: &'a AtomicBool,
    _uninterrupted: Uninterrupted,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.is_held.store(false, Ordering::Release);
    }
}

impl Queue {
    unsafe fn hold<'a>(this: *mut Self) -> Held<'a> {
        let uninterrupted = Uninterrupted::begin();
        let is_held = unsafe { &(*this).is_held };
        while is_held.swap(true, Ordering::Acquire) {
            spin_loop();
        }
        Held {
            is_held,
            _uninterrupted: uninterrupted,
        }
    }

    pub(crate) unsafe fn is_empty(this: *const Self) -> bool {
        unsafe { (&raw const (*this).first).read_volatile().is_null() }
    }
}

impl Call {
    pub(crate) const fn new(routine: Option<Routine>, context: *mut u8) -> Self {
        Self {
            kind: KIND,
            importance: MEDIUM_IMPORTANCE,
            number: 0,
            reserved: 0,
            next: ptr::null_mut(),
            history: 0,
            routine,
            context,
            arguments: [0; 2],
            queued_at: AtomicPtr::new(ptr::null_mut()),
        }
    }

    pub(crate) unsafe fn set_target(this: *mut Self, processor: u16) {
        unsafe { (*this).number = processor + 1 };
    }

    pub(crate) unsafe fn set_importance(this: *mut Self, importance: u8) {
        unsafe { (*this).importance = importance };
    }

    pub(crate) unsafe fn begin(this: *mut Self, routine: Routine, context: *mut u8) {
        unsafe {
            this.write(Self::new(Some(routine), context));
        }
    }
}

pub(crate) unsafe fn queue(call: *mut Call, first: u64, second: u64) -> bool {
    let target = unsafe { (*call).number }.checked_sub(1).map(u32::from);
    let target = target.filter(|&target| target != processor::number());
    let queue = target
        .and_then(processor::deferred_calls_of)
        .unwrap_or_else(processor::deferred_calls);
    let held = unsafe { Queue::hold(queue) };
    unsafe {
        let place = &(*call).queued_at;
        let claimed =
            place.compare_exchange(ptr::null_mut(), queue, Ordering::AcqRel, Ordering::Acquire);
        if claimed.is_err() {
            return false;
        }
        (*call).arguments = [first, second];
        (*call).next = ptr::null_mut();
        if (*queue).first.is_null() {
            ((*queue).first, (*queue).last) = (call, call);
        } else if (*call).importance == HIGH_IMPORTANCE {
            (*call).next = (*queue).first;
            (*queue).first = call;
        } else {
            (*(*queue).last).next = call;
            (*queue).last = call;
        }
    }
    drop(held);
    match target {
        Some(target) => processor::ask_for_dispatch_on(target),
        None => processor::ask_for_dispatch(),
    }
    true
}

pub(crate) unsafe fn remove(call: *mut Call) -> bool {
    unsafe {
        let queue = (*call).queued_at.load(Ordering::Acquire);
        if queue.is_null() {
            return false;
        }
        let _held = Queue::hold(queue);
        let mut place = &raw mut (*queue).first;
        let mut last = ptr::null_mut();
        while !(*place).is_null() && !ptr::eq(*place, call) {
            last = *place;
            place = &raw mut (**place).next;
        }
        if (*place).is_null() {
            return false;
        }
        place.write((*call).next);
        if ptr::eq((*queue).last, call) {
            (*queue).last = last;
        }
        (*call).queued_at.store(ptr::null_mut(), Ordering::Release);
    }
    true
}

fn next() -> Option<(*mut Call, Routine, *mut u8, [u64; 2])> {
    let queue = processor::deferred_calls();
    unsafe {
        let _held = Queue::hold(queue);
        let call = (*queue).first;
        if call.is_null() {
            return None;
        }
        (*queue).first = (*call).next;
        let found = ((*call).context, (*call).arguments);
        let routine = (*call).routine;
        (*call).queued_at.store(ptr::null_mut(), Ordering::Release);
        routine.map(|routine| (call, routine, found.0, found.1))
    }
}

pub(crate) fn flush() {
    const PAUSE: i64 = -1_000;
    while processor::any_has_deferred_calls() {
        let limit = Some(time::due(PAUSE));
        unsafe { dispatcher::wait(&[], false, ptr::null_mut(), limit) };
    }
}

pub(crate) fn run() {
    processor::set_running_deferred_calls(true);
    while let Some((call, routine, context, [first, second])) = next() {
        unsafe { routine(call, context, first, second) };
    }
    processor::set_running_deferred_calls(false);
}
