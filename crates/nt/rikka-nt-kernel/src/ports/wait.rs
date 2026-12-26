use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;
use rustix::thread::futex;

use super::Delivery;
use crate::objects::Deadline;
use crate::thread::wait_on;

const WAITING: u32 = 0;
const GIVEN: u32 = 1;
const ENDED: u32 = 2;

#[derive(Debug, Default)]
pub(super) struct Receiver {
    state: AtomicU32,
    reason: AtomicU32,
    delivery: Mutex<Option<Delivery>>,
}

impl Receiver {
    fn wake(&self) {
        let _ = futex::wake(&self.state, futex::Flags::empty(), 1);
    }

    pub(super) fn give(&self, delivery: Delivery) -> Result<(), Delivery> {
        let mut slot = self.delivery.lock();
        if self.state.load(Ordering::Acquire) != WAITING {
            return Err(delivery);
        }
        *slot = Some(delivery);
        self.state.store(GIVEN, Ordering::Release);
        drop(slot);
        self.wake();
        Ok(())
    }

    pub(super) fn end(&self, reason: NtStatus) {
        let slot = self.delivery.lock();
        if self.state.load(Ordering::Acquire) == WAITING {
            self.reason.store(reason.0, Ordering::Release);
            self.state.store(ENDED, Ordering::Release);
        }
        drop(slot);
        self.wake();
    }

    pub(super) fn is_ended(&self) -> bool {
        self.state.load(Ordering::Acquire) == ENDED && self.reason.load(Ordering::Acquire) != 0
    }

    pub(super) fn reason(&self) -> NtStatus {
        NtStatus(self.reason.load(Ordering::Acquire))
    }

    pub(super) fn wait(&self, deadline: Deadline) -> Option<Delivery> {
        while self.state.load(Ordering::Acquire) == WAITING {
            if wait_on(&self.state, WAITING, deadline) == NtStatus::TIMEOUT {
                return None;
            }
        }
        self.delivery.lock().take()
    }

    pub(super) fn take(&self) -> Option<Delivery> {
        let mut slot = self.delivery.lock();
        let _ = self
            .state
            .compare_exchange(WAITING, ENDED, Ordering::AcqRel, Ordering::Acquire);
        slot.take()
    }
}
