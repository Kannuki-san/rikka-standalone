use std::fmt;
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use rikka_nt_ring0_abi::{ORDER_COUNT, Order, OrderKind, order_state};

use crate::{Error, Result};

/// The status with which the kernel refused something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal(pub u32);

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "refused with {:#010x}", self.0)
    }
}

#[derive(Debug)]
struct Lines {
    are_taken: [bool; ORDER_COUNT],
    are_posted: [bool; ORDER_COUNT],
    has_ended: bool,
}

#[derive(Debug)]
pub(crate) struct Orders {
    address: u64,
    lines: Mutex<Lines>,
    changed: Condvar,
}

impl Orders {
    pub(crate) fn new(address: u64) -> Self {
        Self {
            address,
            lines: Mutex::new(Lines {
                are_taken: [false; ORDER_COUNT],
                are_posted: [false; ORDER_COUNT],
                has_ended: false,
            }),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn address(&self) -> u64 {
        self.address
    }

    fn lines(&self) -> MutexGuard<'_, Lines> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_for<T>(&self, mut find: impl FnMut(&mut Lines) -> Option<T>) -> Result<T> {
        let mut lines = self.lines();
        loop {
            if lines.has_ended {
                return Err(Error::Ended);
            }
            if let Some(found) = find(&mut lines) {
                return Ok(found);
            }
            lines = self
                .changed
                .wait(lines)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn note_done(&self, number: usize, order: *mut Order) -> bool {
        let mut lines = self.lines();
        let was_posted = std::mem::take(&mut lines.are_posted[number]);
        if was_posted {
            unsafe { (*order).state.store(order_state::FREE, Ordering::Release) };
            lines.are_taken[number] = false;
        }
        drop(lines);
        self.changed.notify_all();
        was_posted
    }

    pub(crate) fn end(&self) {
        self.lines().has_ended = true;
        self.changed.notify_all();
    }

    pub(crate) fn begin(
        &self,
        kind: OrderKind,
        arguments: [u64; 3],
        is_posted: bool,
        place: impl Fn(usize) -> Result<*mut Order>,
    ) -> Result<(usize, *mut Order)> {
        let number = self.wait_for(|lines| {
            let free = lines.are_taken.iter().position(|is_taken| !is_taken)?;
            lines.are_taken[free] = true;
            lines.are_posted[free] = is_posted;
            Some(free)
        })?;
        let order = place(number)?;
        unsafe {
            (*order).kind = kind as u32;
            (*order).arguments = arguments;
            (*order).state.store(order_state::ASKED, Ordering::Release);
        }
        Ok((number, order))
    }

    pub(crate) fn wait(&self, number: usize, order: *mut Order) -> Result<Result<u64, Refusal>> {
        let state = unsafe { &(*order).state };
        let is_done = || state.load(Ordering::Acquire) == order_state::DONE;
        self.wait_for(|_| is_done().then_some(()))?;
        let (status, result) = unsafe { ((*order).status, (*order).result) };
        state.store(order_state::FREE, Ordering::Release);
        self.lines().are_taken[number] = false;
        self.changed.notify_all();
        Ok(if status == 0 {
            Ok(result)
        } else {
            Err(Refusal(status))
        })
    }
}
