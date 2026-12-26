use std::alloc::{GlobalAlloc, Layout};
use std::cell::{Cell, UnsafeCell};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use crate::lock::RawMutex;

const REGION_BITS: u32 = 38;
const REGION_LEN: usize = 1 << REGION_BITS;
const SHARED_BASE: usize = 0x6800_0000_0000;
const PRIVATE_BASE: usize = SHARED_BASE + REGION_LEN;

const SPAN_BITS: u32 = 16;
const SPAN_LEN: usize = 1 << SPAN_BITS;
const SPAN_COUNT: usize = REGION_LEN >> SPAN_BITS;
const ORDERS: usize = (REGION_BITS - SPAN_BITS) as usize + 1;

const GRAIN: usize = 16;
const FINE_LIMIT: usize = 128;
const FINE_CLASSES: usize = FINE_LIMIT / GRAIN;
const STEPS_PER_DOUBLING: usize = 4;
const LARGEST_BLOCK: usize = 1 << 15;
const CLASSES: usize = FINE_CLASSES + STEPS_PER_DOUBLING * 8;
const BATCH_LEN: usize = 1 << 14;
const MOST_IN_BATCH: usize = 64;
const RETURNED_LEN: usize = 4 << 20;

const fn class_len(class: usize) -> usize {
    if class < FINE_CLASSES {
        return (class + 1) * GRAIN;
    }
    let beyond = class - FINE_CLASSES;
    let base = FINE_LIMIT << (beyond / STEPS_PER_DOUBLING);
    base + base / STEPS_PER_DOUBLING * (beyond % STEPS_PER_DOUBLING + 1)
}

const fn class_of(len: usize) -> usize {
    if len <= FINE_LIMIT {
        return (len.saturating_sub(1)) / GRAIN;
    }
    let top = (len - 1).ilog2();
    let base = 1usize << top;
    let step = base / STEPS_PER_DOUBLING;
    let doubling = (top - FINE_LIMIT.ilog2()) as usize;
    FINE_CLASSES + doubling * STEPS_PER_DOUBLING + (len - 1 - base) / step
}

const fn batch_of(class: usize) -> usize {
    let count = BATCH_LEN / class_len(class);
    if count > MOST_IN_BATCH {
        MOST_IN_BATCH
    } else if count < 2 {
        2
    } else {
        count
    }
}

const fn span_order(class: usize) -> usize {
    if class_len(class) > SPAN_LEN / 8 {
        2
    } else {
        0
    }
}

struct Node {
    next: *mut Node,
}

#[repr(C, align(64))]
struct Central {
    lock: RawMutex,
    free: UnsafeCell<*mut Node>,
    fresh: UnsafeCell<[usize; 2]>,
}

#[repr(C)]
struct Runs {
    lock: RawMutex,
    heads: UnsafeCell<[u32; ORDERS]>,
    is_ready: UnsafeCell<bool>,
}

const FREE: u8 = 0x80;
const RUN: u8 = 0x40;

#[repr(C)]
struct Region {
    runs: Runs,
    central: [Central; CLASSES],
    kinds: [AtomicU8; SPAN_COUNT],
    links: UnsafeCell<[[u32; 2]; SPAN_COUNT]>,
}

const HEAD_ORDER: usize = (size_of::<Region>().div_ceil(SPAN_LEN))
    .next_power_of_two()
    .ilog2() as usize;

struct Cache {
    heads: [Cell<*mut Node>; CLASSES],
    counts: [Cell<u32>; CLASSES],
}

impl Cache {
    const fn new() -> Self {
        Self {
            heads: [const { Cell::new(std::ptr::null_mut()) }; CLASSES],
            counts: [const { Cell::new(0) }; CLASSES],
        }
    }
}

const NEW: u8 = 0;
const JOINING: u8 = 1;
const LIVE: u8 = 2;
const GONE: u8 = 3;

struct Farewell;

impl Drop for Farewell {
    fn drop(&mut self) {
        flush();
        let _ = STATE.try_with(|state| state.set(GONE));
    }
}

thread_local! {
    static SHARED_CACHE: Cache = const { Cache::new() };
    static PRIVATE_CACHE: Cache = const { Cache::new() };
    static STATE: Cell<u8> = const { Cell::new(NEW) };
    static IS_PRIVATE: Cell<bool> = const { Cell::new(true) };
    static FAREWELL: Farewell = const { Farewell };
}

fn has_cache() -> bool {
    STATE
        .try_with(|state| match state.get() {
            LIVE => true,
            NEW => {
                state.set(JOINING);
                let joined = FAREWELL.try_with(|_| ()).is_ok();
                state.set(if joined { LIVE } else { GONE });
                joined
            }
            _ => false,
        })
        .unwrap_or(false)
}

impl Region {
    fn at(base: usize) -> &'static Self {
        unsafe { &*(base as *const Self) }
    }

    fn base(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }

    fn span_of(&self, address: usize) -> usize {
        (address - self.base()) >> SPAN_BITS
    }

    fn address_of(&self, span: usize) -> usize {
        self.base() + (span << SPAN_BITS)
    }

    unsafe fn link(&self, span: usize) -> *mut [u32; 2] {
        unsafe { &raw mut (*self.links.get())[span] }
    }

    unsafe fn push_run(&self, order: usize, span: usize) {
        unsafe {
            let heads = &mut *self.runs.heads.get();
            let next = heads[order];
            *self.link(span) = [0, next];
            if next != 0 {
                (*self.link(next as usize - 1))[0] = span as u32 + 1;
            }
            heads[order] = span as u32 + 1;
        }
        self.kinds[span].store(FREE | order as u8, Ordering::Relaxed);
    }

    unsafe fn unlink_run(&self, order: usize, span: usize) {
        unsafe {
            let [before, after] = *self.link(span);
            if before == 0 {
                (*self.runs.heads.get())[order] = after;
            } else {
                (*self.link(before as usize - 1))[1] = after;
            }
            if after != 0 {
                (*self.link(after as usize - 1))[0] = before;
            }
        }
        self.kinds[span].store(0, Ordering::Relaxed);
    }

    fn take_run(&self, order: usize) -> Option<usize> {
        self.runs.lock.lock();
        let found = unsafe {
            if !std::mem::replace(&mut *self.runs.is_ready.get(), true) {
                for order in HEAD_ORDER..ORDERS - 1 {
                    self.push_run(order, 1 << order);
                }
            }
            let heads = *self.runs.heads.get();
            (order..ORDERS).find(|size| heads[*size] != 0).map(|size| {
                let span = heads[size] as usize - 1;
                self.unlink_run(size, span);
                for half in (order..size).rev() {
                    self.push_run(half, span + (1 << half));
                }
                span
            })
        };
        unsafe { self.runs.lock.unlock() };
        found
    }

    fn give_run(&self, order: usize, mut span: usize) {
        self.runs.lock.lock();
        let mut order = order;
        unsafe {
            while order + 1 < ORDERS {
                let other = span ^ (1 << order);
                if self.kinds[other].load(Ordering::Relaxed) != FREE | order as u8 {
                    break;
                }
                self.unlink_run(order, other);
                span &= !(1 << order);
                order += 1;
            }
            self.push_run(order, span);
            self.runs.lock.unlock();
        }
    }

    fn refill(&self, class: usize, count: usize) -> (*mut Node, usize) {
        let central = &self.central[class];
        let len = class_len(class);
        central.lock.lock();
        let mut taken: *mut Node = std::ptr::null_mut();
        let mut got = 0;
        unsafe {
            let free = &mut *central.free.get();
            while got < count && !free.is_null() {
                let node = *free;
                *free = (*node).next;
                (*node).next = taken;
                taken = node;
                got += 1;
            }
            let fresh = &mut *central.fresh.get();
            if got == 0 && fresh[1] - fresh[0] < len {
                let order = span_order(class);
                if let Some(span) = self.take_run(order) {
                    for part in 0..1usize << order {
                        self.kinds[span + part].store(class as u8 + 1, Ordering::Relaxed);
                    }
                    let start = self.address_of(span);
                    *fresh = [start, start + (SPAN_LEN << order)];
                }
            }
            while got < count && fresh[1] - fresh[0] >= len {
                let node = fresh[0] as *mut Node;
                fresh[0] += len;
                (*node).next = taken;
                taken = node;
                got += 1;
            }
            central.lock.unlock();
        }
        (taken, got)
    }

    unsafe fn put_back(&self, class: usize, first: *mut Node, last: *mut Node) {
        let central = &self.central[class];
        central.lock.lock();
        unsafe {
            let free = &mut *central.free.get();
            (*last).next = *free;
            *free = first;
            central.lock.unlock();
        }
    }

    fn take_block(&self, class: usize, cache: Option<&Cache>) -> *mut u8 {
        let Some(cache) = cache else {
            return self.refill(class, 1).0.cast();
        };
        let mut head = cache.heads[class].get();
        if head.is_null() {
            let (first, count) = self.refill(class, batch_of(class));
            if first.is_null() {
                return std::ptr::null_mut();
            }
            cache.counts[class].set(count as u32);
            head = first;
        }
        cache.heads[class].set(unsafe { (*head).next });
        cache.counts[class].set(cache.counts[class].get() - 1);
        head.cast()
    }

    unsafe fn give_block(&self, class: usize, block: *mut u8, cache: Option<&Cache>) {
        let node: *mut Node = block.cast();
        let Some(cache) = cache else {
            unsafe { self.put_back(class, node, node) };
            return;
        };
        unsafe { (*node).next = cache.heads[class].get() };
        cache.heads[class].set(node);
        let count = cache.counts[class].get() + 1;
        cache.counts[class].set(count);
        let batch = batch_of(class);
        if count as usize >= batch * 2 {
            unsafe { self.return_batch(class, cache, batch) };
        }
    }

    unsafe fn return_batch(&self, class: usize, cache: &Cache, count: usize) {
        let first = cache.heads[class].get();
        if first.is_null() || count == 0 {
            return;
        }
        let mut last = first;
        for _ in 1..count {
            last = unsafe { (*last).next };
        }
        cache.heads[class].set(unsafe { (*last).next });
        cache.counts[class].set(cache.counts[class].get() - count as u32);
        unsafe { self.put_back(class, first, last) };
    }

    fn take(&self, layout: Layout, cache: Option<&Cache>) -> *mut u8 {
        let len = padded(layout);
        if len <= LARGEST_BLOCK {
            return self.take_block(class_of(len), cache);
        }
        let order = run_order(len);
        let Some(span) = self.take_run(order) else {
            return std::ptr::null_mut();
        };
        self.kinds[span].store(RUN | order as u8, Ordering::Relaxed);
        self.address_of(span) as *mut u8
    }

    unsafe fn give(&self, block: *mut u8, cache: Option<&Cache>) {
        let span = self.span_of(block as usize);
        let kind = self.kinds[span].load(Ordering::Relaxed);
        if kind & RUN == 0 {
            unsafe { self.give_block(kind as usize - 1, block, cache) };
            return;
        }
        let order = usize::from(kind & !RUN);
        let len = SPAN_LEN << order;
        if len >= RETURNED_LEN {
            let advice = if self.base() == SHARED_BASE {
                libc::MADV_REMOVE
            } else {
                libc::MADV_DONTNEED
            };
            unsafe { libc::madvise(block.cast(), len, advice) };
        }
        self.kinds[span].store(0, Ordering::Relaxed);
        self.give_run(order, span);
    }

    fn room(&self, block: *mut u8) -> usize {
        let kind = self.kinds[self.span_of(block as usize)].load(Ordering::Relaxed);
        if kind & RUN == 0 {
            class_len(usize::from(kind) - 1)
        } else {
            SPAN_LEN << (kind & !RUN)
        }
    }

    fn drain(&self, cache: &Cache) {
        for class in 0..CLASSES {
            let count = cache.counts[class].get() as usize;
            unsafe { self.return_batch(class, cache, count) };
        }
    }
}

fn padded(layout: Layout) -> usize {
    if layout.align() <= GRAIN {
        layout.size()
    } else {
        layout.size().max(layout.align()).next_power_of_two()
    }
}

fn run_order(len: usize) -> usize {
    len.div_ceil(SPAN_LEN).next_power_of_two().ilog2() as usize
}

static IS_MAPPED: AtomicBool = AtomicBool::new(false);
static MAPPING: AtomicU32 = AtomicU32::new(0);

#[cold]
fn map_regions() {
    while MAPPING.swap(1, Ordering::Acquire) != 0 {
        std::hint::spin_loop();
    }
    if !IS_MAPPED.load(Ordering::Acquire) {
        for (base, sharing) in [
            (SHARED_BASE, libc::MAP_SHARED),
            (PRIVATE_BASE, libc::MAP_PRIVATE),
        ] {
            let mapped = unsafe {
                libc::mmap(
                    base as *mut _,
                    REGION_LEN,
                    libc::PROT_READ | libc::PROT_WRITE,
                    sharing | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED_NOREPLACE,
                    -1,
                    0,
                )
            };
            if mapped as usize != base {
                std::process::abort();
            }
            unsafe { libc::madvise(mapped, REGION_LEN, libc::MADV_DONTDUMP) };
        }
        unsafe { libc::pthread_atfork(Some(before_split), None, Some(after_split)) };
        IS_MAPPED.store(true, Ordering::Release);
    }
    MAPPING.store(0, Ordering::Release);
}

fn is_ours(block: *mut u8) -> Option<(&'static Region, bool)> {
    let address = block as usize;
    match address.checked_sub(SHARED_BASE)? >> REGION_BITS {
        0 => Some((Region::at(SHARED_BASE), false)),
        1 => Some((Region::at(PRIVATE_BASE), true)),
        _ => None,
    }
}

fn with_cache<T>(is_private: bool, with: impl FnOnce(Option<&Cache>) -> T) -> T {
    if !has_cache() {
        return with(None);
    }
    let cache = if is_private {
        &PRIVATE_CACHE
    } else {
        &SHARED_CACHE
    };
    let mut with = Some(with);
    let done = cache.try_with(|cache| with.take().map(|with| with(Some(cache))));
    match (done, with) {
        (Ok(Some(done)), _) => done,
        (_, Some(with)) => with(None),
        _ => std::process::abort(),
    }
}

/// The allocator of every program that is part of a session.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heap;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !IS_MAPPED.load(Ordering::Acquire) {
            map_regions();
        }
        let is_private = IS_PRIVATE.try_with(Cell::get).unwrap_or(true);
        let region = Region::at(if is_private {
            PRIVATE_BASE
        } else {
            SHARED_BASE
        });
        with_cache(is_private, |cache| region.take(layout, cache))
    }

    unsafe fn dealloc(&self, block: *mut u8, _layout: Layout) {
        if let Some((region, is_private)) = is_ours(block) {
            with_cache(is_private, |cache| unsafe { region.give(block, cache) });
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, len: usize) -> *mut u8 {
        let Some((region, _)) = is_ours(block) else {
            return std::ptr::null_mut();
        };
        let room = region.room(block);
        if len <= room && len > room / 4 {
            return block;
        }
        let Ok(wanted) = Layout::from_size_align(len, layout.align()) else {
            return std::ptr::null_mut();
        };
        let Some(new) = NonNull::new(unsafe { self.alloc(wanted) }) else {
            return std::ptr::null_mut();
        };
        unsafe {
            std::ptr::copy_nonoverlapping(block, new.as_ptr(), layout.size().min(len));
            self.dealloc(block, layout);
        }
        new.as_ptr()
    }
}

extern "C" fn before_split() {
    flush();
}

extern "C" fn after_split() {
    crate::lock::after_split();
    crate::process::after_split();
}

fn flush() {
    let _ = SHARED_CACHE.try_with(|cache| Region::at(SHARED_BASE).drain(cache));
    let _ = PRIVATE_CACHE.try_with(|cache| Region::at(PRIVATE_BASE).drain(cache));
}

/// While it lives, what the thread allocates belongs to its process alone and
/// goes with it.
#[derive(Debug)]
pub struct Private {
    before: bool,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Private {
    #[must_use]
    pub fn enter() -> Self {
        Self::set(true)
    }

    /// The opposite, for calls out of private code into shared state.
    #[must_use]
    pub fn leave() -> Self {
        Self::set(false)
    }

    fn set(is_private: bool) -> Self {
        Self {
            before: IS_PRIVATE.replace(is_private),
            _not_send: std::marker::PhantomData,
        }
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        IS_PRIVATE.set(self.before);
    }
}

const _: () = assert!(class_len(CLASSES - 1) == LARGEST_BLOCK);
const _: () = assert!(class_of(LARGEST_BLOCK) == CLASSES - 1);
const _: () = assert!(CLASSES < RUN as usize);
const _: () = assert!(ORDERS < RUN as usize);
