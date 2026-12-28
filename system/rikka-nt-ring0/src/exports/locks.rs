use core::hint::spin_loop;
use core::ptr;
use core::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};

use rikka_nt_executive::Tag;

use super::{executive, kernel};
use crate::cpu::Uninterrupted;
use crate::dispatcher::{self, Header, kind};
use crate::level::{self, DISPATCH, Level, Spin};
use crate::list::ListEntry;
use crate::panic::stop;
use crate::status::SUCCESS;
use crate::thread::Thread;
use crate::{gate, memory, processor};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Lock"));

const IS_LOCKED: u64 = 1;
const HAS_WAITERS: u64 = 2;
const ONE_SHARER: u64 = 1 << 4;
const FLAGS: u64 = ONE_SHARER - 1;

type PushLock = AtomicU64;

fn change(lock: &PushLock, by: impl Fn(u64) -> Option<u64>) -> Result<u64, u64> {
    lock.try_update(Ordering::AcqRel, Ordering::Acquire, by)
}

fn acquire_push_lock(lock: &PushLock, attempt: impl Fn(u64) -> Option<u64>) {
    while let Err(seen) = change(lock, &attempt) {
        let _ = change(lock, |now| (now == seen).then_some(now | HAS_WAITERS));
        gate::wait_while(ptr::from_ref(lock) as u64, || {
            let now = lock.load(Ordering::Acquire);
            now & HAS_WAITERS != 0 && attempt(now).is_none()
        });
    }
}

fn exclusively(now: u64) -> Option<u64> {
    (now & IS_LOCKED == 0).then_some(now | IS_LOCKED)
}

fn shared(now: u64) -> Option<u64> {
    let is_free = now & IS_LOCKED == 0;
    let is_only_shared = now > FLAGS && now & HAS_WAITERS == 0;
    (is_free || is_only_shared).then_some((now | IS_LOCKED) + ONE_SHARER)
}

fn let_in(lock: &PushLock, before: u64, after: u64) {
    if after & IS_LOCKED == 0 && before & HAS_WAITERS != 0 {
        gate::open(ptr::from_ref(lock) as u64);
    }
}

fn after_release(now: u64) -> u64 {
    if now > FLAGS && now - ONE_SHARER > FLAGS {
        now - ONE_SHARER
    } else {
        0
    }
}

pub(super) unsafe extern "win64" fn release_push_lock(lock: *const PushLock, _flags: u32) {
    let lock = unsafe { &*lock };
    if let Ok(before) = change(lock, |now| Some(after_release(now))) {
        let_in(lock, before, after_release(before));
    }
}

pub(super) unsafe extern "win64" fn acquire_exclusive(lock: *const PushLock, _flags: u32) {
    acquire_push_lock(unsafe { &*lock }, exclusively);
}

pub(super) unsafe extern "win64" fn acquire_shared(lock: *const PushLock, _flags: u32) {
    acquire_push_lock(unsafe { &*lock }, shared);
}

pub(super) unsafe extern "win64" fn try_exclusive(lock: *const PushLock, _flags: u32) -> u8 {
    change(unsafe { &*lock }, exclusively).is_ok().into()
}

pub(super) unsafe extern "win64" fn try_shared(lock: *const PushLock, _flags: u32) -> u8 {
    change(unsafe { &*lock }, shared).is_ok().into()
}

pub(super) unsafe extern "win64" fn try_convert(lock: *const PushLock, _flags: u32) -> u8 {
    let alone = |now: u64| (now & !FLAGS == ONE_SHARER).then_some(now & FLAGS);
    change(unsafe { &*lock }, alone).is_ok().into()
}

pub(super) unsafe extern "win64" fn wake_push_lock(lock: *const PushLock) {
    let lock = unsafe { &*lock };
    let _ = change(lock, |now| {
        (now & HAS_WAITERS != 0).then_some(now & !HAS_WAITERS)
    });
    gate::open(ptr::from_ref(lock) as u64);
}

pub(super) unsafe extern "win64" fn begin_push_lock(lock: *const PushLock, _flags: u32) {
    unsafe { (*lock).store(0, Ordering::Release) };
}

pub(super) unsafe extern "win64" fn acquire_exclusive_part(
    lock: *const PushLock,
    flags: u32,
) -> *const PushLock {
    unsafe { acquire_exclusive(lock, flags) };
    lock
}

pub(super) unsafe extern "win64" fn acquire_shared_part(
    lock: *const PushLock,
    flags: u32,
) -> *const PushLock {
    unsafe { acquire_shared(lock, flags) };
    lock
}

pub(super) extern "win64" fn allocate_push_lock() -> *mut u8 {
    const LEN: usize = 64;
    let Some(made) = memory::take(LEN, TAG) else {
        return ptr::null_mut();
    };
    unsafe { made.write_bytes(0, LEN) };
    made.as_ptr()
}

const IS_EXCLUSIVE: u32 = 1 << 31;

fn acquire_spin_lock(lock: &AtomicU32, is_exclusive: bool) {
    loop {
        let now = lock.load(Ordering::Relaxed);
        let is_free = if is_exclusive {
            now == 0
        } else {
            now & IS_EXCLUSIVE == 0
        };
        let wanted = if is_exclusive { IS_EXCLUSIVE } else { now + 1 };
        let exchanged = is_free
            && lock
                .compare_exchange_weak(now, wanted, Ordering::Acquire, Ordering::Relaxed)
                .is_ok();
        if exchanged {
            return;
        }
        spin_loop();
    }
}

pub(super) unsafe extern "win64" fn spin_exclusive(lock: *const AtomicU32) -> Level {
    let before = level::raise(DISPATCH);
    acquire_spin_lock(unsafe { &*lock }, true);
    before
}

pub(super) unsafe extern "win64" fn spin_shared(lock: *const AtomicU32) -> Level {
    let before = level::raise(DISPATCH);
    acquire_spin_lock(unsafe { &*lock }, false);
    before
}

pub(super) unsafe extern "win64" fn spin_exclusive_as_is(lock: *const AtomicU32) {
    acquire_spin_lock(unsafe { &*lock }, true);
}

pub(super) unsafe extern "win64" fn spin_shared_as_is(lock: *const AtomicU32) {
    acquire_spin_lock(unsafe { &*lock }, false);
}

pub(super) unsafe extern "win64" fn try_exclusive_as_is(lock: *const AtomicU32) -> u8 {
    let lock = unsafe { &*lock };
    lock.compare_exchange(0, IS_EXCLUSIVE, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
        .into()
}

pub(super) unsafe extern "win64" fn try_shared_as_is(lock: *const AtomicU32) -> u8 {
    let more = |count: u32| (count & IS_EXCLUSIVE == 0).then_some(count + 1);
    let taken = unsafe { &*lock }.try_update(Ordering::Acquire, Ordering::Relaxed, more);
    taken.is_ok().into()
}

pub(super) unsafe extern "win64" fn release_exclusive_as_is(lock: *const AtomicU32) {
    unsafe { (*lock).store(0, Ordering::Release) };
}

pub(super) unsafe extern "win64" fn release_shared_as_is(lock: *const AtomicU32) {
    unsafe { (*lock).fetch_sub(1, Ordering::Release) };
}

pub(super) unsafe extern "win64" fn release_exclusive_spin(lock: *const AtomicU32, to: Level) {
    unsafe {
        release_exclusive_as_is(lock);
        level::lower(to);
    }
}

pub(super) unsafe extern "win64" fn release_shared_spin(lock: *const AtomicU32, to: Level) {
    unsafe {
        release_shared_as_is(lock);
        level::lower(to);
    }
}

pub(super) unsafe extern "win64" fn try_convert_spin(lock: *const AtomicU32) -> u8 {
    let lock = unsafe { &*lock };
    lock.compare_exchange(1, IS_EXCLUSIVE, Ordering::AcqRel, Ordering::Relaxed)
        .is_ok()
        .into()
}

pub(super) unsafe extern "win64" fn try_spin_lock(lock: *const AtomicU64) -> u8 {
    let lock = unsafe { &*lock };
    let is_taken = lock.load(Ordering::Relaxed) == 0 && lock.swap(1, Ordering::Acquire) == 0;
    is_taken.into()
}

pub(super) unsafe extern "win64" fn is_spin_lock_free(lock: *const AtomicU64) -> u8 {
    (unsafe { (*lock).load(Ordering::Acquire) } == 0).into()
}

#[repr(C)]
pub(super) struct QueueHandle {
    next: u64,
    lock: *const AtomicU64,
    before: Level,
}

pub(super) unsafe extern "win64" fn acquire_queued(
    lock: *const AtomicU64,
    handle: *mut QueueHandle,
) {
    unsafe {
        let before = level::raise(DISPATCH);
        acquire_queued_as_is(lock, handle);
        (*handle).before = before;
    }
}

pub(super) unsafe extern "win64" fn acquire_queued_as_is(
    lock: *const AtomicU64,
    handle: *mut QueueHandle,
) {
    unsafe {
        kernel::acquire_lock(lock);
        (*handle).next = 0;
        (*handle).lock = lock;
    }
}

pub(super) unsafe extern "win64" fn release_queued(handle: *mut QueueHandle) {
    unsafe {
        let before = (*handle).before;
        release_queued_as_is(handle);
        level::lower(before);
    }
}

pub(super) unsafe extern "win64" fn release_queued_as_is(handle: *mut QueueHandle) {
    unsafe { kernel::release_lock((*handle).lock) };
}

struct Interlocked(*const AtomicU64, #[expect(dead_code)] Uninterrupted);

impl Interlocked {
    unsafe fn begin(lock: *const AtomicU64) -> Self {
        let uninterrupted = Uninterrupted::begin();
        unsafe { kernel::acquire_lock(lock) };
        Self(lock, uninterrupted)
    }
}

impl Drop for Interlocked {
    fn drop(&mut self) {
        unsafe { kernel::release_lock(self.0) };
    }
}

unsafe fn or_null(head: *mut ListEntry, entry: *mut ListEntry) -> *mut ListEntry {
    if ptr::eq(head, entry) {
        ptr::null_mut()
    } else {
        entry
    }
}

pub(super) unsafe extern "win64" fn insert_first(
    head: *mut ListEntry,
    entry: *mut ListEntry,
    lock: *const AtomicU64,
) -> *mut ListEntry {
    unsafe {
        let _held = Interlocked::begin(lock);
        let first = (*head).next;
        ListEntry::insert_before(first, entry);
        or_null(head, first)
    }
}

pub(super) unsafe extern "win64" fn insert_last(
    head: *mut ListEntry,
    entry: *mut ListEntry,
    lock: *const AtomicU64,
) -> *mut ListEntry {
    unsafe {
        let _held = Interlocked::begin(lock);
        let last = (*head).previous;
        ListEntry::insert_before(head, entry);
        or_null(head, last)
    }
}

pub(super) unsafe extern "win64" fn remove_first(
    head: *mut ListEntry,
    lock: *const AtomicU64,
) -> *mut ListEntry {
    unsafe {
        let _held = Interlocked::begin(lock);
        let first = or_null(head, (*head).next);
        if !first.is_null() {
            ListEntry::remove(first);
        }
        first
    }
}

pub(super) unsafe extern "win64" fn push_entry(
    head: *mut *mut u64,
    entry: *mut u64,
    lock: *const AtomicU64,
) -> *mut u64 {
    unsafe {
        let _held = Interlocked::begin(lock);
        let first = head.read();
        entry.cast::<*mut u64>().write(first);
        head.write(entry);
        first
    }
}

pub(super) unsafe extern "win64" fn pop_entry(
    head: *mut *mut u64,
    lock: *const AtomicU64,
) -> *mut u64 {
    unsafe {
        let _held = Interlocked::begin(lock);
        let first = head.read();
        if !first.is_null() {
            head.write(first.cast::<*mut u64>().read());
        }
        first
    }
}

pub(super) unsafe extern "win64" fn add_word(
    to: *mut u32,
    value: u32,
    lock: *const AtomicU64,
) -> u32 {
    unsafe {
        let _held = Interlocked::begin(lock);
        let before = to.read();
        to.write(before.wrapping_add(value));
        before
    }
}

pub(super) unsafe extern "win64" fn add_large(
    result: *mut i64,
    to: *mut i64,
    value: i64,
    lock: *const AtomicU64,
) -> *mut i64 {
    unsafe {
        let _held = Interlocked::begin(lock);
        let before = to.read();
        to.write(before.wrapping_add(value));
        result.write(before);
        result
    }
}

const IS_RUNNING_DOWN: u64 = 1;
const ONE_USER: i64 = 2;

#[repr(C)]
struct RundownWait {
    count: AtomicI64,
    event: [u64; 3],
    spins: u32,
}

unsafe fn wait_for_users<'a>(references: impl Iterator<Item = &'a AtomicU64>) {
    let mut waiting = RundownWait {
        count: AtomicI64::new(0),
        event: [0; 3],
        spins: 0,
    };
    let this = &raw mut waiting;
    unsafe {
        let event = (&raw mut (*this).event).cast::<Header>();
        Header::begin(event, kind::SYNCHRONIZATION_EVENT, 0);
        let mut users = 0_i64;
        for reference in references {
            let ours = this as u64 | IS_RUNNING_DOWN;
            let mark = |now: u64| (now & IS_RUNNING_DOWN == 0).then_some(ours);
            if let Ok(before) = change(reference, mark) {
                users += before.cast_signed() / ONE_USER;
            }
        }
        let left = (*this).count.fetch_add(users, Ordering::AcqRel) + users;
        if left != 0 {
            dispatcher::wait_for(event);
        }
    }
}

pub(super) unsafe extern "win64" fn wait_for_rundown(reference: *const AtomicU64) {
    unsafe {
        let reference = &*reference;
        let is_unused = |now: u64| (now & !IS_RUNNING_DOWN == 0).then_some(IS_RUNNING_DOWN);
        if change(reference, is_unused).is_err() {
            wait_for_users(core::iter::once(reference));
        }
    }
}

#[repr(C)]
pub(super) struct SpreadRundown {
    references: *mut u8,
    pool: *mut u8,
    step: u32,
    count: u32,
}

pub(super) unsafe extern "win64" fn wait_for_spread_rundown(rundown: *const SpreadRundown) {
    unsafe {
        let SpreadRundown {
            references,
            step,
            count,
            ..
        } = rundown.read();
        let one = |index: u32| &*references.add((index * step) as usize).cast::<AtomicU64>();
        wait_for_users((0..count).map(one));
    }
}

const PART_LEN: usize = 64;

fn spread_len() -> usize {
    size_of::<SpreadRundown>() + PART_LEN * (processor::online() as usize + 1)
}

pub(super) extern "win64" fn spread_rundown_len() -> usize {
    spread_len()
}

pub(super) unsafe extern "win64" fn begin_spread_rundown(rundown: *mut SpreadRundown, len: usize) {
    unsafe {
        let parts = rundown.add(1).cast::<u8>();
        let parts = parts.add(parts.align_offset(PART_LEN));
        let room = rundown as usize + len - parts as usize;
        let count = (room / PART_LEN).clamp(1, processor::online() as usize);
        parts.write_bytes(0, count * PART_LEN);
        rundown.write(SpreadRundown {
            references: parts,
            pool: ptr::null_mut(),
            step: PART_LEN as u32,
            count: count as u32,
        });
    }
}

pub(super) extern "win64" fn allocate_spread_rundown(_pool: u32, tag: u32) -> *mut SpreadRundown {
    let len = spread_len();
    let Some(made) = memory::take(len, Tag(tag)) else {
        return ptr::null_mut();
    };
    let made = made.cast::<SpreadRundown>().as_ptr();
    unsafe { begin_spread_rundown(made, len) };
    made
}

#[repr(C)]
pub(super) struct Resource {
    line: ListEntry,
    owners: *mut Owner,
    active: i16,
    flags: u16,
    shared_waiters: u64,
    exclusive_waiters: u64,
    owner: *mut Thread,
    depth: u32,
    reserved: u32,
    entries: u32,
    contentions: u32,
    waiting_shared: u32,
    waiting_exclusive: u32,
    room: u64,
    more: u64,
    lock: AtomicU64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Owner {
    thread: u64,
    depth: u64,
}

const _: () = assert!(size_of::<Resource>() == 0x68);

const HAS_EXCLUSIVE_OWNER: u16 = 0x80;
const FIRST_OWNERS: u64 = 4;
const RESOURCE_NOT_OWNED: u64 = 0xe3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Exclusive,
    Shared,
    SharedBeforeWaiters,
    SharedAfterWaiters,
}

struct HeldResource(*mut Resource, Level);

impl HeldResource {
    unsafe fn hold(resource: *mut Resource) -> Self {
        let before = level::raise(DISPATCH);
        unsafe { kernel::acquire_lock(&raw const (*resource).lock) };
        Self(resource, before)
    }

    fn resource(&mut self) -> &mut Resource {
        unsafe { &mut *self.0 }
    }

    fn owners(&mut self) -> &mut [Owner] {
        let resource = self.resource();
        if resource.owners.is_null() {
            return &mut [];
        }
        unsafe { core::slice::from_raw_parts_mut(resource.owners, resource.room as usize) }
    }

    fn sharer(&mut self, thread: u64) -> Option<&mut Owner> {
        let mut owners = self.owners().iter_mut();
        owners.find(|owner| owner.thread == thread)
    }

    fn add_sharer(&mut self, thread: u64) {
        if let Some(owner) = self.sharer(thread) {
            owner.depth += 1;
            return;
        }
        if self.sharer(0).is_none() {
            self.grow();
        }
        let free = self.sharer(0).expect("room for an owner");
        *free = Owner { thread, depth: 1 };
        self.resource().active += 1;
    }

    fn grow(&mut self) {
        let old = self.resource().owners;
        let room = self.resource().room;
        let new_room = (room * 2).max(FIRST_OWNERS);
        let len = new_room as usize * size_of::<Owner>();
        let made = memory::take(len, TAG).expect("memory for owners of a resource");
        unsafe {
            made.write_bytes(0, len);
            let made = made.cast::<Owner>();
            if let Some(old) = ptr::NonNull::new(old) {
                made.copy_from_nonoverlapping(old, room as usize);
                memory::give_back(old.cast());
            }
            self.resource().owners = made.as_ptr();
        }
        self.resource().room = new_room;
    }

    fn attempt(&mut self, way: Way) -> bool {
        let thread = Thread::current();
        let is_shared = self.sharer(thread as u64).is_some();
        let resource = self.resource();
        if resource.flags & HAS_EXCLUSIVE_OWNER != 0 {
            let is_own = ptr::eq(resource.owner, thread);
            resource.depth += u32::from(is_own);
            return is_own;
        }
        if way == Way::Exclusive {
            if resource.active != 0 {
                return false;
            }
            resource.active = 1;
            resource.flags |= HAS_EXCLUSIVE_OWNER;
            resource.owner = thread;
            resource.depth = 1;
            return true;
        }
        let gives_way = match way {
            Way::SharedBeforeWaiters => false,
            Way::SharedAfterWaiters => resource.waiting_exclusive != 0,
            _ => resource.waiting_exclusive != 0 && resource.active != 0 && !is_shared,
        };
        if gives_way {
            return false;
        }
        self.add_sharer(thread as u64);
        true
    }
}

impl Drop for HeldResource {
    fn drop(&mut self) {
        unsafe {
            kernel::release_lock(&raw const (*self.0).lock);
            level::lower(self.1);
        }
    }
}

unsafe fn acquire(resource: *mut Resource, way: Way, waits: bool) -> bool {
    let address = resource as u64;
    let mut waits_as = [0_u32; 2];
    if way == Way::Exclusive {
        waits_as[1] = 1;
    } else {
        waits_as[0] = 1;
    }
    let count = |held: &mut HeldResource, enters: bool| {
        let resource = held.resource();
        let [shared, exclusive] = waits_as;
        if enters {
            resource.waiting_shared += shared;
            resource.waiting_exclusive += exclusive;
        } else {
            resource.waiting_shared -= shared;
            resource.waiting_exclusive -= exclusive;
        }
    };
    unsafe {
        {
            let mut held = HeldResource::hold(resource);
            if held.attempt(way) {
                return true;
            }
            if !waits {
                return false;
            }
            held.resource().contentions += 1;
            count(&mut held, true);
        }
        let mut is_taken = false;
        while !is_taken {
            gate::wait_while(address, || {
                let mut held = HeldResource::hold(resource);
                count(&mut held, false);
                is_taken = held.attempt(way);
                if !is_taken {
                    count(&mut held, true);
                }
                !is_taken
            });
        }
    }
    true
}

pub(super) unsafe extern "win64" fn begin_resource(resource: *mut Resource) -> u32 {
    unsafe {
        resource.cast::<u8>().write_bytes(0, size_of::<Resource>());
        ListEntry::begin(&raw mut (*resource).line);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn end_resource(resource: *mut Resource) -> u32 {
    unsafe {
        if let Some(owners) = ptr::NonNull::new((*resource).owners) {
            memory::give_back(owners.cast());
            (*resource).owners = ptr::null_mut();
            (*resource).room = 0;
        }
    }
    SUCCESS
}

macro_rules! acquires {
    ($($name:ident => $way:ident;)*) => {
        $(pub(super) unsafe extern "win64" fn $name(resource: *mut Resource, waits: u8) -> u8 {
            unsafe { acquire(resource, Way::$way, waits != 0) }.into()
        })*
    };
}

acquires! {
    resource_exclusive => Exclusive;
    resource_shared => Shared;
    resource_shared_first => SharedBeforeWaiters;
    resource_shared_last => SharedAfterWaiters;
}

pub(super) unsafe extern "win64" fn release_resource_of(resource: *mut Resource, thread: u64) {
    let address = resource as u64;
    let is_free = unsafe {
        let mut held = HeldResource::hold(resource);
        let is_exclusive = held.resource().flags & HAS_EXCLUSIVE_OWNER != 0;
        let depth = if is_exclusive {
            let resource = held.resource();
            resource.depth -= 1;
            if resource.depth == 0 {
                resource.flags &= !HAS_EXCLUSIVE_OWNER;
                resource.owner = ptr::null_mut();
            }
            resource.depth.into()
        } else {
            let Some(owner) = held.sharer(thread) else {
                stop(RESOURCE_NOT_OWNED, [address, thread, 0, 0]);
            };
            owner.depth -= 1;
            if owner.depth == 0 {
                owner.thread = 0;
            }
            owner.depth
        };
        if depth == 0 {
            held.resource().active -= 1;
        }
        held.resource().active == 0
    };
    if is_free {
        gate::open(address);
    }
}

pub(super) unsafe extern "win64" fn release_resource(resource: *mut Resource) {
    unsafe { release_resource_of(resource, Thread::current() as u64) };
}

pub(super) unsafe extern "win64" fn share_resource(resource: *mut Resource) {
    unsafe {
        {
            let mut held = HeldResource::hold(resource);
            let depth = held.resource().depth;
            held.resource().flags &= !HAS_EXCLUSIVE_OWNER;
            held.resource().owner = ptr::null_mut();
            held.resource().depth = 0;
            held.resource().active = 0;
            for _ in 0..depth {
                held.add_sharer(Thread::current() as u64);
            }
        }
        gate::open(resource as u64);
    }
}

pub(super) unsafe extern "win64" fn set_resource_owner(resource: *mut Resource, owner: u64) {
    unsafe {
        let mut held = HeldResource::hold(resource);
        if held.resource().flags & HAS_EXCLUSIVE_OWNER != 0 {
            held.resource().owner = owner as *mut Thread;
        } else if let Some(sharer) = held.sharer(Thread::current() as u64) {
            sharer.thread = owner;
        }
    }
}

pub(super) unsafe extern "win64" fn is_exclusive_owner(resource: *mut Resource) -> u8 {
    unsafe {
        let mut held = HeldResource::hold(resource);
        let resource = held.resource();
        let is_own =
            resource.flags & HAS_EXCLUSIVE_OWNER != 0 && ptr::eq(resource.owner, Thread::current());
        is_own.into()
    }
}

pub(super) unsafe extern "win64" fn depth_of_owner(resource: *mut Resource) -> u32 {
    unsafe {
        if is_exclusive_owner(resource) != 0 {
            return (*resource).depth;
        }
        let mut held = HeldResource::hold(resource);
        let sharer = held.sharer(Thread::current() as u64);
        sharer.map_or(0, |sharer| sharer.depth as u32)
    }
}

pub(super) unsafe extern "win64" fn exclusive_waiters(resource: *mut Resource) -> u32 {
    unsafe { (&raw const (*resource).waiting_exclusive).read_volatile() }
}

pub(super) unsafe extern "win64" fn shared_waiters(resource: *mut Resource) -> u32 {
    unsafe { (&raw const (*resource).waiting_shared).read_volatile() }
}

pub(super) unsafe extern "win64" fn enter_region_exclusively(resource: *mut Resource) -> u64 {
    unsafe {
        executive::enter_region();
        resource_exclusive(resource, 1);
        (*Thread::current()).win32_thread()
    }
}

pub(super) unsafe extern "win64" fn enter_region_shared(resource: *mut Resource) -> u64 {
    unsafe {
        executive::enter_region();
        resource_shared(resource, 1);
        (*Thread::current()).win32_thread()
    }
}

pub(super) unsafe extern "win64" fn release_and_leave_region(resource: *mut Resource) {
    unsafe {
        release_resource(resource);
        executive::leave_region();
    }
}

pub(super) unsafe extern "win64" fn acquire_fast_exclusive(
    resource: *mut Resource,
    _entry: *mut u8,
    waits: u8,
) -> u8 {
    unsafe { acquire(resource, Way::Exclusive, waits != 0) }.into()
}

pub(super) unsafe extern "win64" fn acquire_fast_shared(
    resource: *mut Resource,
    _entry: *mut u8,
    waits: u8,
) -> u8 {
    unsafe { acquire(resource, Way::Shared, waits != 0) }.into()
}

pub(super) unsafe extern "win64" fn release_fast(resource: *mut Resource, _entry: *mut u8) {
    unsafe { release_resource(resource) };
}

pub(super) static RESOURCE_OF_MODULES: Shared = Shared(core::cell::UnsafeCell::new([0; 13]));

#[repr(transparent)]
pub(super) struct Shared(core::cell::UnsafeCell<[u64; 13]>);

unsafe impl Sync for Shared {}

pub(super) fn begin() {
    unsafe { begin_resource(RESOURCE_OF_MODULES.0.get().cast()) };
}

static VOLUME_LOCK: Spin<()> = Spin::new(());

pub(super) unsafe extern "win64" fn acquire_volume_lock(before: *mut Level) {
    unsafe { before.write(VOLUME_LOCK.lock().leak()) };
}

pub(super) unsafe extern "win64" fn release_volume_lock(to: Level) {
    unsafe {
        VOLUME_LOCK.release();
        level::lower(to);
    }
}

pub(super) unsafe extern "win64" fn is_executing_deferred_call() -> u32 {
    processor::runs_deferred_calls().into()
}

pub(super) unsafe extern "win64" fn acquire_numbered(number: u32) -> Level {
    let before = level::raise(DISPATCH);
    unsafe { kernel::acquire_lock(processor::numbered_lock(number as usize)) };
    before
}

pub(super) unsafe extern "win64" fn release_numbered(number: u32, to: Level) {
    unsafe { kernel::release_lock_and_lower(processor::numbered_lock(number as usize), to) };
}
