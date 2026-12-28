//! A lock for what one thread uses nearly always, such as the context a
//! program draws with, and others only now and then.
//!
//! The usual thread enters and leaves without a locked instruction. Those do
//! not only cost their own time: they wait until everything the thread wrote
//! before has arrived, and what a program writes for the graphics processor
//! right before each draw goes to memory behind a slow bus.
//!
//! Another thread first suspends that privilege, for which the kernel makes all
//! processors that run the program pass a barrier (`membarrier`), and gives it
//! back when it is done. A thread that comes often enough without the usual one
//! becomes the usual one.

use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering, compiler_fence};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use rustix::thread::{MembarrierCommand, membarrier};

type ThreadName = usize;

fn this_thread() -> ThreadName {
    thread_local! {
        static NAME: u8 = const { 0 };
    }
    NAME.with(|name| std::ptr::from_ref(name) as usize)
}

fn can_make_all_pass() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| membarrier(MembarrierCommand::RegisterPrivateExpedited).is_ok())
}

/// The privilege of one thread. It never passes on to another, which gets a lane
/// of its own: only so nobody else ever says that its owner is inside.
#[derive(Debug)]
#[repr(align(64))]
struct Lane {
    owner: ThreadName,
    is_inside: AtomicBool,
    is_suspended: AtomicBool,
    was_used: AtomicBool,
}

impl Lane {
    fn of(owner: ThreadName) -> Self {
        Self {
            owner,
            is_inside: AtomicBool::new(false),
            is_suspended: AtomicBool::new(false),
            was_used: AtomicBool::new(false),
        }
    }

    fn enter(&self) -> bool {
        if self.owner != this_thread() {
            return false;
        }
        assert!(
            !self.is_inside.load(Ordering::Relaxed),
            "a thread locked again what it holds"
        );
        self.is_inside.store(true, Ordering::Relaxed);
        compiler_fence(Ordering::SeqCst);
        if self.is_suspended.load(Ordering::Acquire) {
            self.leave();
            return false;
        }
        self.was_used.store(true, Ordering::Relaxed);
        true
    }

    fn leave(&self) {
        self.is_inside.store(false, Ordering::Release);
    }

    fn suspend(&self) {
        if self.is_suspended.load(Ordering::Relaxed) {
            return;
        }
        self.is_suspended.store(true, Ordering::SeqCst);
        membarrier(MembarrierCommand::PrivateExpedited)
            .expect("the kernel makes processors pass a barrier once it was asked whether it can");
        while self.is_inside.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
    }

    fn resume(&self) {
        self.is_suspended.store(false, Ordering::Release);
    }
}

const NOBODY: ThreadName = 0;

/// How often a thread has to come in a row to get the privilege.
const REGULAR: u32 = 32;

/// How many threads can have had it; the others use an ordinary lock.
const MOST_LANES: usize = 64;

#[derive(Debug)]
struct Visits {
    last: ThreadName,
    in_a_row: u32,
    lanes: Vec<NonNull<Lane>>,
}

unsafe impl Send for Visits {}

impl Drop for Visits {
    fn drop(&mut self) {
        for lane in self.lanes.drain(..) {
            drop(unsafe { Box::from_raw(lane.as_ptr()) });
        }
    }
}

impl Visits {
    fn lane_of_last(&mut self) -> Option<NonNull<Lane>> {
        let is_own = |lane: &&NonNull<Lane>| unsafe { lane.as_ref() }.owner == self.last;
        if let Some(known) = self.lanes.iter().find(is_own) {
            return Some(*known);
        }
        if self.lanes.len() == MOST_LANES || !can_make_all_pass() {
            return None;
        }
        let made = NonNull::from(Box::leak(Box::new(Lane::of(self.last))));
        self.lanes.push(made);
        Some(made)
    }
}

/// Protects a value like a [`Mutex`], at nearly no cost for the thread that
/// uses it most.
pub struct Biased<T> {
    lane: AtomicPtr<Lane>,
    visits: Mutex<Visits>,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for Biased<T> {}
unsafe impl<T: Send> Sync for Biased<T> {}

/// Access to the value of a [`Biased`] until it is dropped.
pub struct BiasedGuard<'a, T> {
    lock: &'a Biased<T>,
    way: Way<'a>,
}

enum Way<'a> {
    Lane(&'a Lane),
    Door(MutexGuard<'a, Visits>),
}

impl<T> Biased<T> {
    pub fn new(value: T) -> Self {
        Self {
            lane: AtomicPtr::new(std::ptr::null_mut()),
            visits: Mutex::new(Visits {
                last: NOBODY,
                in_a_row: 0,
                lanes: Vec::new(),
            }),
            value: UnsafeCell::new(value),
        }
    }

    fn current_lane(&self) -> Option<&Lane> {
        unsafe { self.lane.load(Ordering::Acquire).as_ref() }
    }

    pub fn into_inner(self) -> T {
        self.value.into_inner()
    }

    /// Waits until no other thread uses the value.
    ///
    /// Like that of a [`Mutex`], the thread that holds the guard must not lock
    /// again: that panics or never returns.
    pub fn lock(&self) -> BiasedGuard<'_, T> {
        if let Some(lane) = self.current_lane()
            && lane.enter()
        {
            return BiasedGuard {
                lock: self,
                way: Way::Lane(lane),
            };
        }
        self.lock_at_door()
    }

    #[cold]
    fn lock_at_door(&self) -> BiasedGuard<'_, T> {
        let mut visits = self.visits.lock().unwrap_or_else(PoisonError::into_inner);
        let has_owner_been = self.current_lane().is_some_and(|lane| {
            lane.suspend();
            lane.was_used.swap(false, Ordering::Relaxed)
        });
        let visitor = this_thread();
        if visits.last == visitor && !has_owner_been {
            visits.in_a_row += 1;
        } else {
            (visits.last, visits.in_a_row) = (visitor, 1);
        }
        BiasedGuard {
            lock: self,
            way: Way::Door(visits),
        }
    }
}

impl<T> BiasedGuard<'_, T> {
    fn close_door(lock: &Biased<T>, visits: &mut Visits) {
        let current = lock.current_lane();
        let is_owner = current.is_some_and(|lane| lane.owner == visits.last);
        if !is_owner && visits.in_a_row >= REGULAR {
            if let Some(own) = visits.lane_of_last() {
                lock.lane.store(own.as_ptr(), Ordering::Release);
                unsafe { own.as_ref() }.resume();
            }
        } else if let Some(current) = current {
            current.resume();
        }
    }
}

impl<T> Drop for BiasedGuard<'_, T> {
    fn drop(&mut self) {
        match &mut self.way {
            Way::Lane(lane) => lane.leave(),
            Way::Door(visits) => Self::close_door(self.lock, visits),
        }
    }
}

impl<T> Deref for BiasedGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for BiasedGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> std::fmt::Debug for Biased<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Biased").finish_non_exhaustive()
    }
}

impl<T> std::fmt::Debug for BiasedGuard<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BiasedGuard")
            .finish_non_exhaustive()
    }
}
