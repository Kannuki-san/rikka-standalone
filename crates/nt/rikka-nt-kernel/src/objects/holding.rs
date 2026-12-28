use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_abi::NtStatus;

use crate::process::Process;
use crate::thread::Thread;

#[derive(Debug)]
pub(crate) enum Held {
    Process(Arc<Process>),
    Thread(Arc<Thread>),
}

impl Held {
    pub(crate) fn suspend(&self) {
        match self {
            Self::Process(process) => process.suspend(),
            Self::Thread(thread) => {
                thread.suspend();
            }
        }
    }

    pub(crate) fn resume(&self) {
        match self {
            Self::Process(process) => process.resume(),
            Self::Thread(thread) => {
                thread.resume();
            }
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Process(one), Self::Process(other)) => Arc::ptr_eq(one, other),
            (Self::Thread(one), Self::Thread(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Holding {
    held: Held,
    times: AtomicU32,
}

impl Holding {
    pub(crate) fn new(held: Held) -> Self {
        Self {
            held,
            times: AtomicU32::new(0),
        }
    }

    pub(super) fn kind_name(&self) -> &'static str {
        match self.held {
            Held::Process(_) => "ProcessStateChange",
            Held::Thread(_) => "ThreadStateChange",
        }
    }

    pub(crate) fn change(&self, held: &Held, suspends: bool) -> Result<(), NtStatus> {
        if !self.held.is_same(held) {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        if suspends {
            self.times.fetch_add(1, Ordering::AcqRel);
            self.held.suspend();
            return Ok(());
        }
        self.times
            .try_update(Ordering::AcqRel, Ordering::Acquire, |times| {
                times.checked_sub(1)
            })
            .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        self.held.resume();
        Ok(())
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        for _ in 0..self.times.load(Ordering::Acquire) {
            self.held.resume();
        }
    }
}
