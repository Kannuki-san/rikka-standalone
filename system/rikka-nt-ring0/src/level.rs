use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::mem::forget;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

use crate::cpu;

pub(crate) type Level = u8;

pub(crate) const PASSIVE: Level = 0;
pub(crate) const DISPATCH: Level = 2;

pub(crate) fn current() -> Level {
    cpu::priority() as Level
}

pub(crate) fn raise(to: Level) -> Level {
    let old = current();
    if to > old {
        unsafe { cpu::set_priority(to.into()) };
    }
    old
}

pub(crate) unsafe fn lower(to: Level) {
    unsafe { cpu::set_priority(to.into()) };
}

#[derive(Debug, Default)]
pub(crate) struct Spin<T> {
    is_held: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Spin<T> {}

impl<T> Spin<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self {
            is_held: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub(crate) fn lock(&self) -> Held<'_, T> {
        let before = raise(DISPATCH);
        while self.is_held.swap(true, Ordering::Acquire) {
            while self.is_held.load(Ordering::Relaxed) {
                spin_loop();
            }
        }
        Held { lock: self, before }
    }

    pub(crate) unsafe fn unlocked(&self) -> &T {
        unsafe { &*self.value.get() }
    }

    pub(crate) unsafe fn release(&self) {
        self.is_held.store(false, Ordering::Release);
    }
}

#[derive(Debug)]
pub(crate) struct Held<'a, T> {
    lock: &'a Spin<T>,
    before: Level,
}

impl<T> Held<'_, T> {
    pub(crate) fn leak(self) -> Level {
        let before = self.before;
        forget(self);
        before
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        unsafe {
            self.lock.release();
            lower(self.before);
        }
    }
}
