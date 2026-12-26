use std::cell::{Cell, UnsafeCell};
use std::fmt;
use std::io::Write as _;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering, compiler_fence};
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::thread::futex;
use rustix::time::Timespec;

const WAITERS: u32 = 1 << 31;
const OWNER: u32 = (1 << 30) - 1;
const SPINS: u32 = 100;
const OWNER_CHECK: Duration = Duration::from_secs(1);
const LEAVE_LIMIT: Duration = Duration::from_secs(3);
const PLACES: usize = 1024;
const SHARED_PLACE: usize = PLACES - 1;
const SHARED: futex::Flags = futex::Flags::empty();

thread_local! {
    static THREAD: Cell<u32> = const { Cell::new(0) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static PLACE: Cell<usize> = const { Cell::new(NO_PLACE) };
    static RETURNED_PLACE: PlaceReturn = const { PlaceReturn };
}

const NO_PLACE: usize = usize::MAX;

#[repr(align(64))]
struct Place {
    held: AtomicU32,
    is_taken: AtomicBool,
}

static PLACES_OF_THREADS: [Place; PLACES] = [const {
    Place {
        held: AtomicU32::new(0),
        is_taken: AtomicBool::new(false),
    }
}; PLACES];
static PLACE_COUNT: AtomicUsize = AtomicUsize::new(0);
static IS_LEAVING: AtomicBool = AtomicBool::new(false);

fn thread() -> u32 {
    THREAD
        .try_with(|thread| {
            let known = thread.get();
            if known != 0 {
                return known;
            }
            let id = unsafe { libc::gettid() } as u32;
            thread.set(id);
            id
        })
        .unwrap_or_else(|_| unsafe { libc::gettid() } as u32)
}

pub(crate) fn after_split() {
    THREAD.set(0);
    DEPTH.set(0);
    for (index, place) in PLACES_OF_THREADS.iter().enumerate() {
        if index >= PLACE_COUNT.load(Ordering::Relaxed) {
            break;
        }
        place.held.store(0, Ordering::Release);
        place
            .is_taken
            .store(index == PLACE.get(), Ordering::Release);
    }
}

struct PlaceReturn;

impl Drop for PlaceReturn {
    fn drop(&mut self) {
        let place = PLACE.replace(SHARED_PLACE);
        if place < SHARED_PLACE {
            PLACES_OF_THREADS[place]
                .is_taken
                .store(false, Ordering::Release);
        }
    }
}

#[cold]
fn take_place() -> usize {
    PLACE.set(SHARED_PLACE);
    if RETURNED_PLACE.try_with(|_| ()).is_err() {
        return SHARED_PLACE;
    }
    let mut own_places = PLACES_OF_THREADS[..SHARED_PLACE].iter();
    let free = own_places.position(|place| !place.is_taken.swap(true, Ordering::Acquire));
    if let Some(place) = free {
        PLACE_COUNT.fetch_max(place + 1, Ordering::SeqCst);
        PLACE.set(place);
    }
    free.unwrap_or(SHARED_PLACE)
}

fn note_depth(before: u32, depth: u32) {
    DEPTH.set(depth);
    let place = match PLACE.get() {
        NO_PLACE => take_place(),
        place => place,
    };
    let held = &PLACES_OF_THREADS[place].held;
    if place != SHARED_PLACE {
        held.store(depth, Ordering::Release);
    } else {
        held.fetch_add(depth.wrapping_sub(before), Ordering::SeqCst);
    }
}

fn enter() {
    let depth = DEPTH.get();
    note_depth(depth, depth + 1);
    compiler_fence(Ordering::SeqCst);
}

fn stay_if_leaving(release: impl FnOnce()) {
    compiler_fence(Ordering::SeqCst);
    if IS_LEAVING.load(Ordering::SeqCst) && DEPTH.get() == 1 {
        release();
        leave();
        loop {
            unsafe { libc::pause() };
        }
    }
}

fn leave() {
    let depth = DEPTH.get();
    note_depth(depth, depth.wrapping_sub(1));
}

/// Whether this process is about to end, so that no other thread of it gets
/// anywhere.
pub fn is_leaving() -> bool {
    IS_LEAVING.load(Ordering::SeqCst)
}

/// Keeps all other threads of this process from taking locks again, and waits
/// until they hold none.
pub fn stop_others() {
    if IS_LEAVING.swap(true, Ordering::SeqCst) {
        loop {
            unsafe { libc::pause() };
        }
    }
    let own = DEPTH.get() + 1;
    note_depth(own - 1, own);
    let end = Instant::now() + LEAVE_LIMIT;
    let held = || -> u32 {
        let count = PLACE_COUNT.load(Ordering::SeqCst);
        PLACES_OF_THREADS[..count]
            .iter()
            .chain([&PLACES_OF_THREADS[SHARED_PLACE]])
            .map(|place| place.held.load(Ordering::SeqCst))
            .sum()
    };
    while held() > own && Instant::now() < end {
        std::thread::yield_now();
    }
}

fn is_alive(thread: u32) -> bool {
    const ENDED: &[u8] = b"ZX";
    const BEFORE_STATE: &[u8] = b") ";
    let mut path = [0; 32];
    let mut rest = &mut path[..];
    if write!(rest, "/proc/{thread}/stat").is_err() {
        return true;
    }
    let left = rest.len();
    let path = &path[..path.len() - left];
    let mut text = [0; 64];
    let read = rustix::fs::open(path, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())
        .and_then(|file| rustix::io::read(file, &mut text));
    let Ok(len) = read else {
        return !matches!(read, Err(Errno::NOENT | Errno::SRCH));
    };
    let mut places = text[..len].windows(BEFORE_STATE.len());
    let state = places
        .rposition(|bytes| bytes == BEFORE_STATE)
        .and_then(|at| text.get(at + BEFORE_STATE.len()));
    !state.is_some_and(|state| ENDED.contains(state))
}

fn sleep(word: &AtomicU32, value: u32, limit: Option<Duration>) -> bool {
    let limit = limit.map(|limit| Timespec {
        tv_sec: limit.as_secs() as i64,
        tv_nsec: limit.subsec_nanos().into(),
    });
    !matches!(
        futex::wait(word, SHARED, value, limit.as_ref()),
        Err(Errno::TIMEDOUT)
    )
}

#[derive(Debug, Default)]
#[repr(transparent)]
pub(crate) struct RawMutex(AtomicU32);

impl RawMutex {
    pub(crate) const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    pub(crate) fn lock(&self) {
        enter();
        self.lock_again();
        stay_if_leaving(|| self.unlock_only());
    }

    fn lock_again(&self) {
        let own = thread();
        if self
            .0
            .compare_exchange(0, own, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            self.contend(own);
        }
    }

    #[cold]
    fn contend(&self, own: u32) {
        for _ in 0..SPINS {
            if self.0.load(Ordering::Relaxed) == 0
                && self
                    .0
                    .compare_exchange(0, own, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
            {
                return;
            }
            std::hint::spin_loop();
        }
        loop {
            let value = self.0.load(Ordering::Relaxed);
            if value & OWNER == 0 {
                let taken = own | WAITERS;
                if self
                    .0
                    .compare_exchange(value, taken, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
                {
                    return;
                }
                continue;
            }
            let marked = value | WAITERS;
            if value != marked
                && self
                    .0
                    .compare_exchange(value, marked, Ordering::Relaxed, Ordering::Relaxed)
                    .is_err()
            {
                continue;
            }
            leave();
            let is_woken = sleep(&self.0, marked, Some(OWNER_CHECK));
            enter();
            if !is_woken && !is_alive(value & OWNER) {
                let taken = own | WAITERS;
                if self
                    .0
                    .compare_exchange(marked, taken, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
                {
                    return;
                }
            }
        }
    }

    fn try_lock(&self) -> bool {
        enter();
        let is_taken = self
            .0
            .compare_exchange(0, thread(), Ordering::Acquire, Ordering::Relaxed)
            .is_ok();
        if is_taken {
            stay_if_leaving(|| self.unlock_only());
        } else {
            leave();
        }
        is_taken
    }

    fn unlock_only(&self) {
        if self.0.swap(0, Ordering::Release) & WAITERS != 0 {
            let _ = futex::wake(&self.0, SHARED, 1);
        }
    }

    pub(crate) unsafe fn unlock(&self) {
        self.unlock_only();
        leave();
    }
}

/// A lock for what processes share.
#[derive(Default)]
pub struct Mutex<T: ?Sized> {
    raw: RawMutex,
    value: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

/// A value that is set once, by whichever process is first. That of the
/// standard library lets only threads of one process wait for each other.
pub struct OnceLock<T> {
    is_set: AtomicBool,
    value: Mutex<Option<T>>,
}

impl<T> OnceLock<T> {
    pub const fn new() -> Self {
        Self {
            is_set: AtomicBool::new(false),
            value: Mutex::new(None),
        }
    }

    pub fn get(&self) -> Option<&T> {
        if !self.is_set.load(Ordering::Acquire) {
            return None;
        }
        unsafe { &*self.value.value.get() }.as_ref()
    }

    /// Sets the value, or gives it back if there is one already.
    pub fn set(&self, value: T) -> Result<(), T> {
        let mut place = self.value.lock();
        if place.is_some() {
            return Err(value);
        }
        *place = Some(value);
        self.is_set.store(true, Ordering::Release);
        Ok(())
    }

    /// The value, made now if there is none; others wait for it meanwhile.
    pub fn get_or_init(&self, make: impl FnOnce() -> T) -> &T {
        if let Some(value) = self.get() {
            return value;
        }
        let mut place = self.value.lock();
        if place.is_none() {
            *place = Some(make());
            self.is_set.store(true, Ordering::Release);
        }
        drop(place);
        self.get().expect("the value is never taken out")
    }
}

impl<T> Default for OnceLock<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> From<T> for OnceLock<T> {
    fn from(value: T) -> Self {
        Self {
            is_set: AtomicBool::new(true),
            value: Mutex::new(Some(value)),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for OnceLock<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("OnceLock")
            .field(&self.get())
            .finish()
    }
}

/// Lets go of a [`Mutex`] when dropped.
#[must_use]
pub struct MutexGuard<'a, T: ?Sized> {
    mutex: &'a Mutex<T>,
    _not_send: std::marker::PhantomData<*const ()>,
}

unsafe impl<T: ?Sized + Sync> Sync for MutexGuard<'_, T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Self {
            raw: RawMutex::new(),
            value: UnsafeCell::new(value),
        }
    }

    pub fn into_inner(self) -> T {
        self.value.into_inner()
    }
}

impl<T: ?Sized> Mutex<T> {
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.raw.lock();
        self.guard()
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        self.raw.try_lock().then(|| self.guard())
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }

    fn guard(&self) -> MutexGuard<'_, T> {
        MutexGuard {
            mutex: self,
            _not_send: std::marker::PhantomData,
        }
    }
}

impl<T> From<T> for Mutex<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for Mutex<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = formatter.debug_struct("Mutex");
        match self.try_lock() {
            Some(value) => shown.field("value", &&*value).finish(),
            None => shown.finish_non_exhaustive(),
        }
    }
}

impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.mutex.value.get() }
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for MutexGuard<'_, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        unsafe { self.mutex.raw.unlock() };
    }
}

/// Whether a wait ended because its time was up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitTimeoutResult(bool);

impl WaitTimeoutResult {
    #[must_use]
    pub fn timed_out(self) -> bool {
        self.0
    }
}

/// Lets threads of any process wait for a change of what a [`Mutex`] guards.
#[derive(Debug, Default)]
pub struct Condvar(AtomicU32);

impl Condvar {
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    fn sleep<T: ?Sized>(&self, guard: &MutexGuard<'_, T>, limit: Option<Duration>) -> bool {
        let raw = &guard.mutex.raw;
        let turn = self.0.load(Ordering::Relaxed);
        raw.unlock_only();
        leave();
        let is_woken = sleep(&self.0, turn, limit);
        enter();
        raw.lock_again();
        stay_if_leaving(|| raw.unlock_only());
        is_woken
    }

    pub fn wait<'a, T: ?Sized>(&self, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
        self.sleep(&guard, None);
        guard
    }

    pub fn wait_while<'a, T: ?Sized>(
        &self,
        mut guard: MutexGuard<'a, T>,
        mut condition: impl FnMut(&mut T) -> bool,
    ) -> MutexGuard<'a, T> {
        while condition(&mut guard) {
            self.sleep(&guard, None);
        }
        guard
    }

    pub fn wait_timeout<'a, T: ?Sized>(
        &self,
        guard: MutexGuard<'a, T>,
        limit: Duration,
    ) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
        let is_woken = self.sleep(&guard, Some(limit));
        (guard, WaitTimeoutResult(!is_woken))
    }

    pub fn wait_timeout_while<'a, T: ?Sized>(
        &self,
        mut guard: MutexGuard<'a, T>,
        limit: Duration,
        mut condition: impl FnMut(&mut T) -> bool,
    ) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
        let end = Instant::now() + limit;
        while condition(&mut guard) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return (guard, WaitTimeoutResult(true));
            }
            self.sleep(&guard, Some(left));
        }
        (guard, WaitTimeoutResult(false))
    }

    pub fn notify_one(&self) {
        self.0.fetch_add(1, Ordering::Release);
        let _ = futex::wake(&self.0, SHARED, 1);
    }

    pub fn notify_all(&self) {
        self.0.fetch_add(1, Ordering::Release);
        let _ = futex::wake(&self.0, SHARED, i32::MAX as u32);
    }
}

/// A lock many threads may hold to read, or one to write.
///
/// Readers are counted; writers hold the count at its limit and first take a
/// mutex, which keeps them in order and stops new readers from passing them.
#[derive(Default)]
pub struct RwLock<T: ?Sized> {
    writers: RawMutex,
    readers: AtomicU32,
    value: UnsafeCell<T>,
}

const WRITING: u32 = 1 << 31;

unsafe impl<T: ?Sized + Send> Send for RwLock<T> {}
unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T> {}

/// Lets go of a [`RwLock`] held to read when dropped.
#[must_use]
pub struct RwLockReadGuard<'a, T: ?Sized> {
    lock: &'a RwLock<T>,
    _not_send: std::marker::PhantomData<*const ()>,
}

/// Lets go of a [`RwLock`] held to write when dropped.
#[must_use]
pub struct RwLockWriteGuard<'a, T: ?Sized> {
    lock: &'a RwLock<T>,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl<T> RwLock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            writers: RawMutex::new(),
            readers: AtomicU32::new(0),
            value: UnsafeCell::new(value),
        }
    }

    pub fn into_inner(self) -> T {
        self.value.into_inner()
    }
}

impl<T: ?Sized> RwLock<T> {
    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        enter();
        loop {
            let before = self.readers.fetch_add(1, Ordering::Acquire);
            if before & WRITING == 0 {
                stay_if_leaving(|| self.leave_reading());
                return RwLockReadGuard {
                    lock: self,
                    _not_send: std::marker::PhantomData,
                };
            }
            self.leave_reading();
            self.writers.lock_again();
            self.writers.unlock_only();
        }
    }

    fn leave_reading(&self) {
        if self.readers.fetch_sub(1, Ordering::Release) == WRITING | 1 {
            let _ = futex::wake(&self.readers, SHARED, 1);
        }
    }

    pub fn write(&self) -> RwLockWriteGuard<'_, T> {
        enter();
        self.writers.lock_again();
        stay_if_leaving(|| self.writers.unlock_only());
        let mut value = self.readers.fetch_or(WRITING, Ordering::Acquire) | WRITING;
        while value != WRITING {
            sleep(&self.readers, value, Some(OWNER_CHECK));
            value = self.readers.load(Ordering::Acquire);
        }
        RwLockWriteGuard {
            lock: self,
            _not_send: std::marker::PhantomData,
        }
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLock<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("RwLock").finish_non_exhaustive()
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLockReadGuard<'_, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for RwLockWriteGuard<'_, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

impl<T: ?Sized> Deref for RwLockReadGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T: ?Sized> Drop for RwLockReadGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.leave_reading();
        leave();
    }
}

impl<T: ?Sized> Deref for RwLockWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T: ?Sized> DerefMut for RwLockWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T: ?Sized> Drop for RwLockWriteGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.readers.fetch_and(!WRITING, Ordering::Release);
        unsafe { self.lock.writers.unlock() };
    }
}
