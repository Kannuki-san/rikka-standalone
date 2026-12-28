use core::arch::asm;
use core::cell::UnsafeCell;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, Ordering};

use crate::deferred::Call;
use crate::dispatcher::{self, Header, Semaphore, kind};
use crate::io::Device;
use crate::level::{self, Level, Spin};
use crate::list::ListEntry;
use crate::panic::stop;
use crate::thread::{self, Thread};
use crate::{asynchronous, gate, memory, object};

const APC: Level = 1;

#[repr(C)]
pub(super) struct FastMutex {
    count: AtomicI32,
    owner: *mut Thread,
    waiters: AtomicU32,
    event: [u64; 3],
    before: u32,
}

const IS_FREE: i32 = 1;
const IS_HELD: i32 = 0;

impl FastMutex {
    unsafe fn is_taken(this: *mut Self) -> bool {
        let count = unsafe { &(*this).count };
        count
            .compare_exchange(IS_FREE, IS_HELD, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

pub(super) unsafe extern "win64" fn begin_fast_mutex(mutex: *mut FastMutex) {
    unsafe {
        (*mutex).count.store(IS_FREE, Ordering::Release);
        (*mutex).owner = ptr::null_mut();
        (*mutex).waiters.store(0, Ordering::Release);
        let event = (&raw mut (*mutex).event).cast::<Header>();
        Header::begin(event, kind::SYNCHRONIZATION_EVENT, 0);
    }
}

pub(super) unsafe extern "win64" fn acquire_fast_mutex_as_is(mutex: *mut FastMutex) {
    unsafe {
        if !FastMutex::is_taken(mutex) {
            (*mutex).waiters.fetch_add(1, Ordering::AcqRel);
            while !FastMutex::is_taken(mutex) {
                let is_held = || (*mutex).count.load(Ordering::Acquire) != IS_FREE;
                gate::wait_while(mutex as u64, is_held);
            }
            (*mutex).waiters.fetch_sub(1, Ordering::AcqRel);
        }
        (*mutex).owner = Thread::current();
    }
}

pub(super) unsafe extern "win64" fn try_fast_mutex_as_is(mutex: *mut FastMutex) -> u8 {
    unsafe {
        let is_taken = FastMutex::is_taken(mutex);
        if is_taken {
            (*mutex).owner = Thread::current();
        }
        is_taken.into()
    }
}

pub(super) unsafe extern "win64" fn release_fast_mutex_as_is(mutex: *mut FastMutex) {
    unsafe {
        (*mutex).owner = ptr::null_mut();
        (*mutex).count.store(IS_FREE, Ordering::SeqCst);
        if (*mutex).waiters.load(Ordering::SeqCst) != 0 {
            gate::open(mutex as u64);
        }
    }
}

pub(super) unsafe extern "win64" fn release_fast_mutex_and_leave_region(mutex: *mut FastMutex) {
    unsafe {
        release_fast_mutex_as_is(mutex);
        leave_region();
    }
}

pub(super) unsafe extern "win64" fn try_fast_mutex(mutex: *mut FastMutex) -> u8 {
    let before = level::raise(APC);
    unsafe {
        let is_taken = try_fast_mutex_as_is(mutex);
        if is_taken != 0 {
            (*mutex).before = before.into();
        } else {
            level::lower(before);
        }
        is_taken
    }
}

pub(super) unsafe extern "win64" fn acquire_guarded_mutex(mutex: *mut FastMutex) {
    unsafe {
        enter_guarded_region();
        acquire_fast_mutex_as_is(mutex);
    }
}

pub(super) unsafe extern "win64" fn release_guarded_mutex(mutex: *mut FastMutex) {
    unsafe {
        release_fast_mutex_as_is(mutex);
        leave_guarded_region();
    }
}

pub(super) unsafe extern "win64" fn try_guarded_mutex(mutex: *mut FastMutex) -> u8 {
    unsafe {
        enter_guarded_region();
        let is_taken = try_fast_mutex_as_is(mutex);
        if is_taken == 0 {
            leave_guarded_region();
        }
        is_taken
    }
}

pub(super) unsafe extern "win64" fn acquire_fast_mutex(mutex: *mut FastMutex) {
    let before = level::raise(APC);
    unsafe {
        acquire_fast_mutex_as_is(mutex);
        (*mutex).before = before.into();
    }
}

pub(super) unsafe extern "win64" fn release_fast_mutex(mutex: *mut FastMutex) {
    unsafe {
        let before = (*mutex).before as Level;
        release_fast_mutex_as_is(mutex);
        level::lower(before);
    }
}

pub(super) unsafe extern "win64" fn enter_region() {
    unsafe { *Thread::apc_disable(Thread::current()) -= 1 };
}

pub(super) unsafe extern "win64" fn leave_region() {
    unsafe {
        let count = Thread::apc_disable(Thread::current());
        *count += 1;
        if *count == 0 {
            asynchronous::consider();
        }
    }
}

pub(super) unsafe extern "win64" fn enter_guarded_region() {
    unsafe { *Thread::special_apc_disable(Thread::current()) -= 1 };
}

pub(super) unsafe extern "win64" fn leave_guarded_region() {
    unsafe {
        let count = Thread::special_apc_disable(Thread::current());
        *count += 1;
        if *count == 0 {
            asynchronous::consider();
        }
    }
}

pub(super) unsafe extern "win64" fn are_all_apcs_disabled() -> u8 {
    let disabled = unsafe { *Thread::special_apc_disable(Thread::current()) } != 0;
    u8::from(disabled || level::current() >= APC)
}

pub(super) unsafe extern "win64" fn are_apcs_disabled() -> u8 {
    let disabled = unsafe { *Thread::apc_disable(Thread::current()) } != 0;
    u8::from(disabled || level::current() >= APC)
}

unsafe fn exchange_line(head: *mut [u64; 2], old: &mut [u64; 2], new: [u64; 2]) -> bool {
    let is_done: u8;
    let [mut low, mut high] = *old;
    unsafe {
        asm!(
            "xchg r9, rbx",
            "lock cmpxchg16b [r8]",
            "mov rbx, r9",
            "sete r10b",
            inout("r9") new[0] => _,
            in("r8") head,
            lateout("r10b") is_done,
            inout("rax") low,
            inout("rdx") high,
            in("rcx") new[1],
        );
    }
    *old = [low, high];
    is_done != 0
}

const NEXT_MASK: u64 = !0xf;
const ONE_MORE: u64 = 0x1_0001;
const ONE_LESS: u64 = 0xffff;

pub(super) unsafe extern "win64" fn push(head: *mut [u64; 2], entry: *mut u64) -> *mut u64 {
    unsafe {
        let mut old = head.read_volatile();
        loop {
            let first = old[1] & NEXT_MASK;
            entry.write(first);
            let count = old[0] as u16;
            let kept = old[0] & !0xffff | u64::from(count);
            let new = [
                kept.wrapping_add(ONE_MORE),
                entry as u64 | old[1] & !NEXT_MASK,
            ];
            if exchange_line(head, &mut old, new) {
                return first as *mut u64;
            }
        }
    }
}

pub(super) unsafe extern "win64" fn pop(head: *mut [u64; 2]) -> *mut u64 {
    unsafe {
        let mut old = head.read_volatile();
        loop {
            let first = (old[1] & NEXT_MASK) as *mut u64;
            if first.is_null() {
                return first;
            }
            let new = [
                old[0].wrapping_add(ONE_LESS),
                first.read_volatile() | old[1] & !NEXT_MASK,
            ];
            if exchange_line(head, &mut old, new) {
                return first;
            }
        }
    }
}

pub(super) unsafe extern "win64" fn take_all(head: *mut [u64; 2]) -> *mut u64 {
    unsafe {
        let mut old = head.read_volatile();
        loop {
            let first = (old[1] & NEXT_MASK) as *mut u64;
            let new = [old[0] & !ONE_LESS, old[1] & !NEXT_MASK];
            if first.is_null() || exchange_line(head, &mut old, new) {
                return first;
            }
        }
    }
}

pub(super) unsafe extern "win64" fn depth(head: *const u16) -> u16 {
    unsafe { head.read_volatile() }
}

type Take = unsafe extern "win64" fn(u32, usize, u32) -> *mut u8;
type Give = unsafe extern "win64" fn(*mut u8);

#[repr(C)]
pub(super) struct Lookaside {
    head: [u64; 2],
    depth: u16,
    most: u16,
    takes: u32,
    misses: u32,
    gives: u32,
    give_misses: u32,
    kind: u32,
    tag: u32,
    len: u32,
    take: Take,
    give: Give,
    line: ListEntry,
    more: [u64; 6],
}

const _: () = assert!(size_of::<Lookaside>() == 0x80);

pub(super) unsafe extern "win64" fn begin_lookaside(
    list: *mut Lookaside,
    take: Option<Take>,
    give: Option<Give>,
    _flags: u32,
    len: usize,
    tag: u32,
    _depth: u16,
) {
    const DEPTH: u16 = 32;
    const MOST: u16 = 256;
    unsafe {
        list.write(Lookaside {
            head: [0; 2],
            depth: DEPTH,
            most: MOST,
            takes: 0,
            misses: 0,
            gives: 0,
            give_misses: 0,
            kind: 0,
            tag,
            len: len as u32,
            take: take.unwrap_or(super::pool::allocate_tagged),
            give: give.unwrap_or(super::pool::free),
            line: ListEntry::NONE,
            more: [0; 6],
        });
        ListEntry::begin(&raw mut (*list).line);
    }
}

pub(super) unsafe extern "win64" fn end_lookaside(list: *mut Lookaside) {
    unsafe {
        while let Some(block) = NonNull::new(pop((&raw mut (*list).head).cast())) {
            ((*list).give)(block.as_ptr().cast());
        }
    }
}

pub(super) unsafe extern "win64" fn take_from_lookaside(list: *mut Lookaside) -> *mut u8 {
    unsafe {
        let found = pop((&raw mut (*list).head).cast());
        if found.is_null() {
            return ((*list).take)((*list).kind, (*list).len as usize, (*list).tag);
        }
        found.cast()
    }
}

pub(super) unsafe extern "win64" fn give_to_lookaside(list: *mut Lookaside, block: *mut u8) {
    unsafe {
        let head = &raw mut (*list).head;
        if depth(head.cast()) >= (*list).depth {
            ((*list).give)(block);
        } else {
            push(head.cast(), block.cast());
        }
    }
}

pub(super) type WorkRoutine = unsafe extern "win64" fn(*mut u8, *mut u8);
type ExtendedWorkRoutine = unsafe extern "win64" fn(*mut u8, *mut u8, *mut WorkItem);

#[derive(Clone, Copy)]
enum Work {
    None,
    Plain(WorkRoutine),
    Extended(ExtendedWorkRoutine),
    Bare(thread::Routine),
}

#[repr(C)]
pub(super) struct WorkItem {
    line: ListEntry,
    owner: *mut u8,
    context: *mut u8,
    work: Work,
}

#[repr(C)]
pub(super) struct BareItem {
    line: ListEntry,
    routine: thread::Routine,
    context: *mut u8,
}

struct Workers {
    count: UnsafeCell<Semaphore>,
    first: AtomicPtr<QueuedWork>,
}

struct QueuedWork {
    next: *mut QueuedWork,
    item: *mut WorkItem,
    owner: *mut u8,
    context: *mut u8,
    work: Work,
}

unsafe impl Sync for Workers {}

static WORKERS: Workers = Workers {
    count: UnsafeCell::new(Semaphore::EMPTY),
    first: AtomicPtr::new(ptr::null_mut()),
};
static WORK_LINE: Spin<()> = Spin::new(());

pub(crate) fn begin_workers() {
    const COUNT: usize = 4;
    const PRIORITY: i8 = 12;
    super::locks::begin();
    unsafe { Semaphore::begin(WORKERS.count.get(), 0, i32::MAX) };
    for _ in 0..COUNT {
        let made = thread::create(serve_work, ptr::null_mut(), PRIORITY);
        let made = made.expect("memory for a thread");
        unsafe { object::dereference(made.cast()) };
    }
}

fn queue_work(item: *mut WorkItem, owner: *mut u8, context: *mut u8, work: Work) {
    const TAG: rikka_nt_executive::Tag = rikka_nt_executive::Tag(u32::from_le_bytes(*b"Work"));
    let made = memory::take(size_of::<QueuedWork>(), TAG).expect("memory for work");
    let made = made.cast::<QueuedWork>().as_ptr();
    unsafe {
        made.write(QueuedWork {
            next: ptr::null_mut(),
            item,
            owner,
            context,
            work,
        });
        {
            let _line = WORK_LINE.lock();
            let mut place = WORKERS.first.as_ptr();
            while !(*place).is_null() {
                place = &raw mut (**place).next;
            }
            place.write(made);
        }
        let _ = Semaphore::release(WORKERS.count.get(), 1);
    }
}

unsafe extern "win64" fn serve_work(_: *mut u8) {
    loop {
        unsafe {
            dispatcher::wait(&[WORKERS.count.get().cast()], false, ptr::null_mut(), None);
            let first = {
                let _line = WORK_LINE.lock();
                let first = WORKERS.first.load(Ordering::Relaxed);
                if first.is_null() {
                    continue;
                }
                WORKERS.first.store((*first).next, Ordering::Relaxed);
                first
            };
            let QueuedWork {
                item,
                owner,
                context,
                work,
                ..
            } = first.read();
            memory::give_back(NonNull::new_unchecked(first.cast()));
            match work {
                Work::None => {}
                Work::Plain(routine) => routine(owner, context),
                Work::Extended(routine) => routine(owner, context, item),
                Work::Bare(routine) => routine(context),
            }
            if let Some(owner) = NonNull::new(owner) {
                object::dereference(owner);
            }
        }
    }
}

pub(super) unsafe extern "win64" fn allocate_work_item(owner: *mut Device) -> *mut WorkItem {
    const TAG: u32 = u32::from_le_bytes(*b"IoWi");
    unsafe {
        let item = super::pool::allocate_tagged(0, size_of::<WorkItem>(), TAG).cast::<WorkItem>();
        if !item.is_null() {
            begin_work_item(owner.cast(), item);
        }
        item
    }
}

pub(super) unsafe extern "win64" fn begin_work_item(owner: *mut u8, item: *mut WorkItem) {
    unsafe {
        item.write(WorkItem {
            line: ListEntry::NONE,
            owner,
            context: ptr::null_mut(),
            work: Work::None,
        });
    }
}

pub(super) extern "win64" fn work_item_len() -> u32 {
    size_of::<WorkItem>() as u32
}

unsafe fn queue_item(item: *mut WorkItem, work: Work, context: *mut u8) {
    unsafe {
        let owner = (*item).owner;
        if let Some(owner) = NonNull::new(owner) {
            object::reference(owner);
        }
        queue_work(item, owner, context, work);
    }
}

pub(super) unsafe extern "win64" fn queue_work_item(
    item: *mut WorkItem,
    routine: WorkRoutine,
    _queue: u32,
    context: *mut u8,
) {
    unsafe { queue_item(item, Work::Plain(routine), context) };
}

pub(super) unsafe extern "win64" fn queue_work_item_extended(
    item: *mut WorkItem,
    routine: ExtendedWorkRoutine,
    _queue: u32,
    context: *mut u8,
) {
    unsafe { queue_item(item, Work::Extended(routine), context) };
}

pub(super) unsafe extern "win64" fn queue_bare_item(item: *mut BareItem, _queue: u32) {
    unsafe {
        let BareItem {
            routine, context, ..
        } = item.read();
        queue_work(
            ptr::null_mut(),
            ptr::null_mut(),
            context,
            Work::Bare(routine),
        );
    }
}

pub(super) unsafe extern "win64" fn remove_deferred_call(call: *mut Call) -> u8 {
    unsafe { crate::deferred::remove(call) }.into()
}

pub(super) unsafe extern "win64" fn bug_check(
    code: u32,
    first: u64,
    second: u64,
    third: u64,
    fourth: u64,
) -> ! {
    stop(code.into(), [first, second, third, fourth])
}

type ExtendedTake = unsafe extern "win64" fn(u32, usize, u32, *mut Lookaside) -> *mut u8;
type ExtendedGive = unsafe extern "win64" fn(*mut u8, *mut Lookaside);

unsafe extern "win64" fn take_for_extended(
    kind: u32,
    len: usize,
    tag: u32,
    _list: *mut Lookaside,
) -> *mut u8 {
    unsafe { super::pool::allocate_tagged(kind, len, tag) }
}

unsafe extern "win64" fn give_for_extended(block: *mut u8, _list: *mut Lookaside) {
    unsafe { super::pool::free(block) };
}

pub(super) unsafe extern "win64" fn begin_extended_lookaside(
    list: *mut Lookaside,
    take: Option<ExtendedTake>,
    give: Option<ExtendedGive>,
    kind: u32,
    _flags: u32,
    len: usize,
    tag: u32,
    depth: u16,
) -> u32 {
    unsafe {
        let take: Take = core::mem::transmute(take.unwrap_or(take_for_extended));
        let give: Give = core::mem::transmute(give.unwrap_or(give_for_extended));
        begin_lookaside(list, Some(take), Some(give), 0, len, tag, depth);
        (*list).kind = kind;
    }
    0
}

pub(super) unsafe extern "win64" fn end_extended_lookaside(list: *mut Lookaside) {
    unsafe {
        let give: ExtendedGive = core::mem::transmute((*list).give);
        while let Some(block) = NonNull::new(pop((&raw mut (*list).head).cast())) {
            give(block.as_ptr().cast(), list);
        }
    }
}

pub(super) unsafe extern "win64" fn take_from_extended_lookaside(list: *mut Lookaside) -> *mut u8 {
    unsafe {
        let found = pop((&raw mut (*list).head).cast());
        if found.is_null() {
            let take: ExtendedTake = core::mem::transmute((*list).take);
            return take((*list).kind, (*list).len as usize, (*list).tag, list);
        }
        found.cast()
    }
}

pub(super) unsafe extern "win64" fn give_to_extended_lookaside(
    list: *mut Lookaside,
    block: *mut u8,
) {
    unsafe {
        let head = &raw mut (*list).head;
        if depth(head.cast()) >= (*list).depth {
            let give: ExtendedGive = core::mem::transmute((*list).give);
            give(block, list);
        } else {
            push(head.cast(), block.cast());
        }
    }
}

pub(super) unsafe extern "win64" fn bug_check_plainly(code: u32) -> ! {
    stop(code.into(), [0; 4])
}

pub(super) unsafe extern "win64" fn try_queue_work_item(
    item: *mut WorkItem,
    routine: WorkRoutine,
    queue: u32,
    context: *mut u8,
) -> u8 {
    unsafe { queue_work_item(item, routine, queue, context) };
    1
}

pub(super) unsafe extern "win64" fn try_queue_bare_item(item: *mut BareItem, queue: u32) -> u8 {
    unsafe { queue_bare_item(item, queue) };
    1
}
