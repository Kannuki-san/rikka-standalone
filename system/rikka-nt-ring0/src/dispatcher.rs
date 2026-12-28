use core::cell::{Cell, UnsafeCell};
use core::mem::{forget, offset_of, size_of};
use core::ptr::{self, NonNull};

use crate::level::{self, DISPATCH, Held, PASSIVE, Spin};
use crate::list::ListEntry;
use crate::process::Process;
use crate::status::{SUCCESS, TIMEOUT};
use crate::thread::{self, OWN_BLOCKS, State, Thread};
use crate::{apic, deferred, foreign, processor, time, user};

pub(crate) mod kind {
    pub(crate) const NOTIFICATION_EVENT: u8 = 0;
    pub(crate) const SYNCHRONIZATION_EVENT: u8 = 1;
    pub(crate) const MUTANT: u8 = 2;
    pub(crate) const PROCESS: u8 = 3;
    pub(crate) const QUEUE: u8 = 4;
    pub(crate) const SEMAPHORE: u8 = 5;
    pub(crate) const THREAD: u8 = 6;
    pub(crate) const NOTIFICATION_TIMER: u8 = 8;
    pub(crate) const SYNCHRONIZATION_TIMER: u8 = 9;
}

const ABANDONED: u32 = 0x80;
const KERNEL_APC: u32 = 0x100;
const SEMAPHORE_LIMIT_EXCEEDED: u32 = 0xc000_0047;
const MUTANT_NOT_OWNED: u32 = 0xc000_0046;

const PRIORITIES: usize = 32;
const QUANTUM: u64 = 200_000;
const TICKS_PER_MILLISECOND: u64 = 10_000;

const IS_FOREIGN: u8 = 0x80;
const WAITS_FOR_ALL: u8 = 0;
const WAITS_FOR_ANY: u8 = 1;

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Header {
    kind: u8,
    signalling: u8,
    len: u8,
    flags: u8,
    signal: i32,
    waiters: ListEntry,
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct WaitBlock {
    entry: ListEntry,
    mode: u8,
    state: u8,
    key: u16,
    spare: i32,
    thread: *mut Thread,
    object: *mut Header,
    more: u64,
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Timer {
    header: Header,
    due: u64,
    entry: ListEntry,
    deferred: *mut deferred::Call,
    processor: u16,
    kind: u16,
    period: u32,
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Mutant {
    header: Header,
    entry: ListEntry,
    owner: *mut Thread,
    flags: u8,
    disables_apcs: u8,
}

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Semaphore {
    header: Header,
    limit: i32,
}

const _: () = {
    assert!(size_of::<Header>() == 0x18);
    assert!(size_of::<WaitBlock>() == 0x30);
    assert!(size_of::<Timer>() == 0x40);
    assert!(size_of::<Mutant>() == 0x38);
    assert!(size_of::<Semaphore>() == 0x20);
};

impl Header {
    pub(crate) unsafe fn begin(this: *mut Self, kind: u8, signal: i32) {
        unsafe {
            (*this).kind = kind;
            (*this).signalling = 0;
            (*this).len = (size_of::<Self>() / 4) as u8;
            (*this).flags = 0;
            (*this).signal = signal;
            ListEntry::begin(&raw mut (*this).waiters);
        }
    }

    pub(crate) unsafe fn mark_foreign(this: *mut Self) {
        unsafe { (*this).flags |= IS_FOREIGN };
    }

    pub(crate) unsafe fn is_foreign(this: *const Self) -> bool {
        unsafe { (*this).flags & IS_FOREIGN != 0 }
    }

    pub(crate) unsafe fn signal(this: *const Self) -> i32 {
        if unsafe { Self::is_foreign(this) } {
            return unsafe { foreign::signal(this) };
        }
        unsafe { (&raw const (*this).signal).read_volatile() }
    }
}

impl Timer {
    pub(crate) unsafe fn begin(this: *mut Self, kind: u8) {
        unsafe {
            this.cast::<u8>().write_bytes(0, size_of::<Self>());
            Header::begin(&raw mut (*this).header, kind, 0);
        }
    }

    unsafe fn is_set(this: *const Self) -> bool {
        unsafe { !(*this).entry.next.is_null() }
    }
}

pub(crate) struct Ready {
    lines: [UnsafeCell<ListEntry>; PRIORITIES],
    summary: Cell<u32>,
    timers: UnsafeCell<ListEntry>,
    dead: UnsafeCell<ListEntry>,
}

unsafe impl Send for Ready {}

static DISPATCHER: Spin<Ready> = Spin::new(Ready {
    lines: [const { UnsafeCell::new(ListEntry::NONE) }; PRIORITIES],
    summary: Cell::new(0),
    timers: UnsafeCell::new(ListEntry::NONE),
    dead: UnsafeCell::new(ListEntry::NONE),
});

unsafe fn thread_in(line: *mut ListEntry) -> *mut Thread {
    unsafe { line.byte_sub(offset_of!(Thread, line)).cast() }
}

unsafe fn block_in(entry: *mut ListEntry) -> *mut WaitBlock {
    entry.cast()
}

unsafe fn timer_in(entry: *mut ListEntry) -> *mut Timer {
    unsafe { entry.byte_sub(offset_of!(Timer, entry)).cast() }
}

impl Ready {
    pub(crate) unsafe fn interrupt(&self, thread: *mut Thread, may_run: bool) {
        unsafe {
            match (*thread).state {
                State::Running if ptr::eq(thread, Thread::current()) => {
                    apic::interrupt_itself(apic::ASYNCHRONOUS);
                }
                State::Running => apic::interrupt((*thread).processor, apic::ASYNCHRONOUS),
                State::Waiting if may_run && (*thread).wait_level == PASSIVE => {
                    self.unwait(thread, KERNEL_APC);
                }
                _ => {}
            }
        }
    }

    fn begin(&self) {
        for head in self.lines.iter().chain([&self.timers, &self.dead]) {
            unsafe { ListEntry::begin(head.get()) };
        }
    }

    fn candidate(&self) -> Option<*mut Thread> {
        let here = 1 << processor::number();
        let mut summary = self.summary.get();
        while let Some(priority) = summary.checked_ilog2() {
            let head = self.lines[priority as usize].get();
            unsafe {
                let mut line = (*head).next;
                while !ptr::eq(line, head) {
                    let thread = thread_in(line);
                    if (*thread).affinity & here != 0 {
                        return Some(thread);
                    }
                    line = (*line).next;
                }
            }
            summary &= !(1 << priority);
        }
        None
    }

    fn highest(&self) -> Option<i8> {
        self.candidate()
            .map(|thread| unsafe { (*thread).priority() })
    }

    unsafe fn leave_line(&self, thread: *mut Thread) {
        unsafe {
            let priority = (*thread).priority() as usize % PRIORITIES;
            ListEntry::remove(&raw mut (*thread).line);
            if ListEntry::is_empty(self.lines[priority].get()) {
                self.summary.update(|summary| summary & !(1 << priority));
            }
        }
    }

    unsafe fn line_up(&self, thread: *mut Thread) {
        unsafe {
            let priority = (*thread).priority() as usize % PRIORITIES;
            (*thread).state = State::Ready;
            ListEntry::insert_before(self.lines[priority].get(), &raw mut (*thread).line);
            self.summary.update(|summary| summary | 1 << priority);
        }
    }

    unsafe fn ready(&self, thread: *mut Thread) {
        unsafe {
            self.line_up(thread);
            processor::wake_for((*thread).priority(), (*thread).affinity);
        }
    }

    fn pick(&self) -> Option<*mut Thread> {
        let thread = self.candidate()?;
        unsafe { self.leave_line(thread) };
        Some(thread)
    }

    unsafe fn is_signalled(object: *mut Header, thread: *mut Thread) -> bool {
        unsafe {
            let is_own =
                (*object).kind == kind::MUTANT && ptr::eq((*object.cast::<Mutant>()).owner, thread);
            (*object).signal > 0 || is_own
        }
    }

    unsafe fn satisfy(object: *mut Header, thread: *mut Thread) -> u32 {
        unsafe {
            match (*object).kind {
                kind::SYNCHRONIZATION_EVENT | kind::SYNCHRONIZATION_TIMER => (*object).signal = 0,
                kind::SEMAPHORE | kind::QUEUE => (*object).signal -= 1,
                kind::MUTANT => {
                    let mutant = object.cast::<Mutant>();
                    (*object).signal -= 1;
                    if (*object).signal == 0 {
                        (*mutant).owner = thread;
                        ListEntry::insert_before(
                            &raw mut (*thread).mutants,
                            &raw mut (*mutant).entry,
                        );
                        if (*mutant).flags & 1 != 0 {
                            (*mutant).flags &= !1;
                            return ABANDONED;
                        }
                    }
                }
                _ => {}
            }
            SUCCESS
        }
    }

    unsafe fn take_all(thread: *mut Thread, blocks: *mut WaitBlock, count: usize) -> Option<u32> {
        unsafe {
            let object = |index: usize| (*blocks.add(index)).object;
            if (0..count).any(|index| !Self::is_signalled(object(index), thread)) {
                return None;
            }
            Some((0..count).fold(SUCCESS, |status, index| {
                status | Self::satisfy(object(index), thread)
            }))
        }
    }

    unsafe fn unwait(&self, thread: *mut Thread, status: u32) {
        unsafe {
            let blocks = (*thread).wait_blocks;
            for index in 0..usize::from((*thread).wait_count) {
                ListEntry::remove(&raw mut (*blocks.add(index)).entry);
            }
            let timer = &raw mut (*thread).timer;
            if Timer::is_set(timer) {
                Self::unset(timer);
            }
            let limit = &raw mut (*thread).own_blocks[OWN_BLOCKS - 1];
            if !(*limit).entry.next.is_null() {
                ListEntry::remove(&raw mut (*limit).entry);
                (*limit).entry = ListEntry::NONE;
            }
            (*thread).wait_status = status.into();
            self.ready(thread);
        }
    }

    unsafe fn wake(&self, object: *mut Header) {
        unsafe {
            let head = &raw mut (*object).waiters;
            let mut entry = (*head).next;
            while !ptr::eq(entry, head) && (*object).signal > 0 {
                let block = block_in(entry);
                let thread = (*block).thread;
                let status = if (*block).mode == WAITS_FOR_ANY {
                    Some(u32::from((*block).key) | Self::satisfy(object, thread))
                } else {
                    let count = usize::from((*thread).wait_count);
                    Self::take_all(thread, (*thread).wait_blocks, count)
                };
                match status {
                    Some(status) => {
                        self.unwait(thread, status);
                        entry = (*head).next;
                    }
                    None => entry = (*entry).next,
                }
            }
        }
    }

    unsafe fn unset(timer: *mut Timer) {
        unsafe {
            ListEntry::remove(&raw mut (*timer).entry);
            (*timer).entry = ListEntry::NONE;
        }
    }

    unsafe fn set(&self, timer: *mut Timer, due: u64) {
        unsafe {
            (*timer).due = due;
            let head = self.timers.get();
            let mut place = (*head).next;
            while !ptr::eq(place, head) && (*timer_in(place)).due <= due {
                place = (*place).next;
            }
            ListEntry::insert_before(place, &raw mut (*timer).entry);
            if ptr::eq((*head).next, &raw const (*timer).entry) {
                processor::alarm(due);
            }
        }
    }

    unsafe fn expire(&self) {
        unsafe {
            let head = self.timers.get();
            while !ListEntry::is_empty(head) {
                let timer = timer_in((*head).next);
                let now = time::interrupt_time();
                if (*timer).due > now {
                    processor::alarm((*timer).due);
                    return;
                }
                Self::unset(timer);
                if (*timer).period != 0 {
                    let period = u64::from((*timer).period) * TICKS_PER_MILLISECOND;
                    self.set(timer, (*timer).due + period);
                }
                (*timer).header.signal = 1;
                self.wake(&raw mut (*timer).header);
                if !(*timer).deferred.is_null() {
                    deferred::queue((*timer).deferred, 0, 0);
                }
            }
        }
    }
}

unsafe fn swap(dispatcher: Held<'_, Ready>) {
    unsafe {
        let current = Thread::current();
        let next = dispatcher.pick().unwrap_or_else(processor::idle_thread);
        let quantum_end = time::interrupt_time() + QUANTUM;
        if dispatcher.summary.get() != 0 {
            processor::wake_idle();
            processor::alarm(quantum_end);
        }
        (*next).state = State::Running;
        (*next).quantum_end = quantum_end;
        (*next).processor = processor::number();
        if (*next).apc_state.kernel_pending != 0 {
            apic::interrupt_itself(apic::ASYNCHRONOUS);
        }
        forget(dispatcher);
        if !ptr::eq(current, next) {
            processor::set_current_thread(next);
            Process::enter((*next).apc_state.process);
            thread::switch(&raw mut (*current).saved_stack, (*next).saved_stack);
        }
        finish_switch();
    }
}

pub(crate) unsafe fn finish_switch() {
    unsafe { DISPATCHER.release() };
}

pub(crate) fn hold() -> Held<'static, Ready> {
    DISPATCHER.lock()
}

pub(crate) fn begin() {
    DISPATCHER.lock().begin();
}

pub(crate) unsafe fn start(thread: *mut Thread) {
    unsafe { DISPATCHER.lock().ready(thread) };
}

pub(crate) fn reconsider() {
    let dispatcher = DISPATCHER.lock();
    processor::note_considered();
    unsafe {
        dispatcher.expire();
        let current = Thread::current();
        let is_idle = ptr::eq(current, processor::idle_thread());
        let is_over = time::interrupt_time() >= (*current).quantum_end;
        let gives_way = dispatcher.highest().is_some_and(|highest| {
            let own = (*current).priority();
            is_idle || highest > own || is_over && highest == own
        });
        if !is_idle && !processor::is_among((*current).affinity) {
            dispatcher.ready(current);
            return swap(dispatcher);
        }
        if !gives_way {
            if dispatcher.highest() == Some((*current).priority()) {
                processor::alarm((*current).quantum_end);
            }
            return;
        }
        if !is_idle {
            dispatcher.line_up(current);
        }
        swap(dispatcher);
    }
}

pub(crate) unsafe fn wait_for(object: *mut Header) -> u32 {
    unsafe { wait(&[object], false, ptr::null_mut(), None) }
}

pub(crate) unsafe fn wait(
    objects: &[*mut Header],
    for_all: bool,
    blocks: *mut WaitBlock,
    limit: Option<u64>,
) -> u32 {
    if foreign::any(objects) {
        return unsafe { foreign::wait(objects, for_all, limit) };
    }
    unsafe { user::let_go_before_waiting() };
    loop {
        let before = level::raise(DISPATCH);
        unsafe { (*Thread::current()).wait_level = before };
        let status = unsafe { wait_at_dispatch(objects, for_all, blocks, limit) };
        unsafe { level::lower(before) };
        if status != KERNEL_APC {
            return status;
        }
    }
}

unsafe fn wait_at_dispatch(
    objects: &[*mut Header],
    for_all: bool,
    blocks: *mut WaitBlock,
    limit: Option<u64>,
) -> u32 {
    let dispatcher = DISPATCHER.lock();
    let thread = Thread::current();
    unsafe {
        let blocks = if objects.len() < OWN_BLOCKS {
            (&raw mut (*thread).own_blocks).cast()
        } else {
            blocks
        };
        for (index, &object) in objects.iter().enumerate() {
            if !for_all && Ready::is_signalled(object, thread) {
                return index as u32 | Ready::satisfy(object, thread);
            }
            let block = blocks.add(index);
            (*block).object = object;
            (*block).thread = thread;
            (*block).key = if for_all { 0 } else { index as u16 };
            (*block).mode = if for_all {
                WAITS_FOR_ALL
            } else {
                WAITS_FOR_ANY
            };
        }
        if for_all && let Some(status) = Ready::take_all(thread, blocks, objects.len()) {
            return status;
        }
        if limit.is_some_and(|due| due <= time::interrupt_time()) {
            return TIMEOUT;
        }
        for (index, &object) in objects.iter().enumerate() {
            let entry = &raw mut (*blocks.add(index)).entry;
            ListEntry::insert_before(&raw mut (*object).waiters, entry);
        }
        (*thread).wait_blocks = blocks;
        (*thread).wait_count = objects.len() as u8;
        (*thread).state = State::Waiting;
        if let Some(due) = limit {
            let timer = &raw mut (*thread).timer;
            let block = &raw mut (*thread).own_blocks[OWN_BLOCKS - 1];
            (*timer).header.signal = 0;
            (*block).object = &raw mut (*timer).header;
            (*block).thread = thread;
            (*block).key = TIMEOUT as u16;
            (*block).mode = WAITS_FOR_ANY;
            let waiters = &raw mut (*timer).header.waiters;
            ListEntry::insert_before(waiters, &raw mut (*block).entry);
            dispatcher.set(timer, due);
        }
        swap(dispatcher);
        (*thread).wait_status as u32
    }
}

pub(crate) fn leave() -> ! {
    level::raise(DISPATCH);
    let dispatcher = DISPATCHER.lock();
    let thread = Thread::current();
    unsafe {
        let mutants = &raw mut (*thread).mutants;
        while !ListEntry::is_empty(mutants) {
            let entry = (*mutants).next;
            let mutant: *mut Mutant = entry.byte_sub(offset_of!(Mutant, entry)).cast();
            ListEntry::remove(entry);
            (*mutant).owner = ptr::null_mut();
            (*mutant).flags |= 1;
            (*mutant).header.signal = 1;
            dispatcher.wake(&raw mut (*mutant).header);
        }
        (*thread).state = State::Terminated;
        (*thread).header.signal = 1;
        dispatcher.wake(&raw mut (*thread).header);
        ListEntry::insert_before(dispatcher.dead.get(), &raw mut (*thread).line);
        let count = thread::dead_count();
        (*count).header.signal += 1;
        dispatcher.wake(count.cast());
        swap(dispatcher);
    }
    unreachable!("a thread that ended runs")
}

pub(crate) fn take_dead() -> Option<NonNull<Thread>> {
    let dispatcher = DISPATCHER.lock();
    let dead = dispatcher.dead.get();
    unsafe {
        if ListEntry::is_empty(dead) {
            return None;
        }
        let line = (*dead).next;
        ListEntry::remove(line);
        NonNull::new(thread_in(line))
    }
}

pub(crate) unsafe fn set_signal(object: *mut Header, signal: i32) -> i32 {
    if unsafe { Header::is_foreign(object) } {
        return unsafe { foreign::set_signal(object, signal) };
    }
    let dispatcher = DISPATCHER.lock();
    unsafe {
        let before = (*object).signal;
        (*object).signal = signal;
        if signal > 0 {
            dispatcher.wake(object);
        }
        before
    }
}

pub(crate) unsafe fn add_signal(object: *mut Header, count: i32) -> i32 {
    let dispatcher = DISPATCHER.lock();
    unsafe {
        let before = (*object).signal;
        (*object).signal += count;
        dispatcher.wake(object);
        before
    }
}

pub(crate) unsafe fn pulse_signal(object: *mut Header) -> i32 {
    let dispatcher = DISPATCHER.lock();
    unsafe {
        let before = (*object).signal;
        (*object).signal = 1;
        dispatcher.wake(object);
        (*object).signal = 0;
        before
    }
}

impl Semaphore {
    pub(crate) const EMPTY: Self = Self {
        header: Header {
            kind: kind::SEMAPHORE,
            signalling: 0,
            len: 0,
            flags: 0,
            signal: 0,
            waiters: ListEntry::NONE,
        },
        limit: 0,
    };

    pub(crate) unsafe fn begin(this: *mut Self, count: i32, limit: i32) {
        unsafe {
            Header::begin(&raw mut (*this).header, kind::SEMAPHORE, count);
            (*this).limit = limit;
        }
    }

    pub(crate) unsafe fn release(this: *mut Self, count: i32) -> Result<i32, u32> {
        if unsafe { Header::is_foreign(this.cast()) } {
            return Ok(unsafe { foreign::release(this.cast(), count) });
        }
        let dispatcher = DISPATCHER.lock();
        unsafe {
            let before = (*this).header.signal;
            let after = before
                .checked_add(count)
                .filter(|&after| after <= (*this).limit && after >= before)
                .ok_or(SEMAPHORE_LIMIT_EXCEEDED)?;
            (*this).header.signal = after;
            dispatcher.wake(&raw mut (*this).header);
            Ok(before)
        }
    }
}

impl Mutant {
    pub(crate) unsafe fn begin(this: *mut Self) {
        unsafe {
            Header::begin(&raw mut (*this).header, kind::MUTANT, 1);
            ListEntry::begin(&raw mut (*this).entry);
            (*this).owner = ptr::null_mut();
            (*this).flags = 0;
            (*this).disables_apcs = 1;
        }
    }

    pub(crate) unsafe fn begin_plain(this: *mut Self, is_owned: bool) {
        unsafe {
            Self::begin(this);
            (*this).disables_apcs = 0;
            if is_owned {
                let _dispatcher = DISPATCHER.lock();
                Ready::satisfy(&raw mut (*this).header, Thread::current());
            }
        }
    }

    pub(crate) unsafe fn release(this: *mut Self) -> Result<i32, u32> {
        let dispatcher = DISPATCHER.lock();
        unsafe {
            if !ptr::eq((*this).owner, Thread::current()) {
                return Err(MUTANT_NOT_OWNED);
            }
            let before = (*this).header.signal;
            (*this).header.signal += 1;
            if (*this).header.signal == 1 {
                (*this).owner = ptr::null_mut();
                ListEntry::remove(&raw mut (*this).entry);
                dispatcher.wake(&raw mut (*this).header);
            }
            Ok(before)
        }
    }
}

pub(crate) unsafe fn set_timer(
    timer: *mut Timer,
    due: u64,
    period: u32,
    call: *mut deferred::Call,
) -> bool {
    let dispatcher = DISPATCHER.lock();
    unsafe {
        let was_set = Timer::is_set(timer);
        if was_set {
            Ready::unset(timer);
        }
        (*timer).header.signal = 0;
        (*timer).deferred = call;
        (*timer).period = period;
        dispatcher.set(timer, due);
        was_set
    }
}

pub(crate) unsafe fn cancel_timer(timer: *mut Timer) -> bool {
    let _dispatcher = DISPATCHER.lock();
    unsafe {
        let was_set = Timer::is_set(timer);
        if was_set {
            Ready::unset(timer);
        }
        was_set
    }
}

pub(crate) fn set_affinity(affinity: u64) -> u64 {
    let old = unsafe { set_affinity_of(Thread::current(), affinity) };
    if old == thread::ANYWHERE { 0 } else { old }
}

pub(crate) unsafe fn set_affinity_of(thread: *mut Thread, affinity: u64) -> u64 {
    let before = level::raise(DISPATCH);
    let old = {
        let dispatcher = DISPATCHER.lock();
        unsafe {
            let old = (*thread).affinity;
            (*thread).affinity = affinity;
            match (*thread).state {
                State::Ready => {
                    dispatcher.leave_line(thread);
                    dispatcher.ready(thread);
                }
                State::Running if ptr::eq(thread, Thread::current()) => {
                    if !processor::is_among(affinity) {
                        dispatcher.ready(thread);
                        swap(dispatcher);
                    }
                }
                State::Running => processor::ask_for_dispatch_on((*thread).processor),
                State::Waiting | State::Terminated => {}
            }
            old
        }
    };
    unsafe { level::lower(before) };
    old
}

pub(crate) unsafe fn set_priority(thread: *mut Thread, priority: i8) -> i8 {
    let dispatcher = DISPATCHER.lock();
    unsafe {
        let old = (*thread).priority();
        let is_ready = matches!((*thread).state, State::Ready);
        if is_ready {
            dispatcher.leave_line(thread);
        }
        (*thread).apc_state.priority = priority;
        if is_ready {
            dispatcher.ready(thread);
        } else if ptr::eq(thread, Thread::current()) && priority < old {
            processor::ask_for_dispatch();
        }
        old
    }
}

pub(crate) fn on_dispatch() {
    deferred::run();
    reconsider();
}
