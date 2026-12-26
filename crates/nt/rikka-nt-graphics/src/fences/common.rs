use std::sync::Arc;

use rikka_nt_shared::{Condvar, Mutex};

use crate::shared::{Backing, Held, Shareable, SharedSignal};

/// How far a fence will get by what was handed over to the processor.
#[derive(Debug)]
pub struct Progress {
    handed_over: Mutex<u64>,
    changed: Condvar,
}

impl Progress {
    #[must_use]
    pub fn new(value: u64) -> Self {
        Self {
            handed_over: Mutex::new(value),
            changed: Condvar::new(),
        }
    }

    #[must_use]
    pub fn value(&self) -> u64 {
        *self.handed_over.lock()
    }

    pub(crate) fn set(&self, value: u64) {
        *self.handed_over.lock() = value;
        self.changed.notify_all();
    }

    /// Notes that work that signals a value was handed over.
    pub fn raise(&self, value: u64) {
        let mut handed_over = self.handed_over.lock();
        *handed_over = (*handed_over).max(value);
        drop(handed_over);
        self.changed.notify_all();
    }

    /// Waits until `is_enough` says so of the value; whoever changes something
    /// else it depends on has to [`nudge`](Self::nudge).
    pub fn wait_until(&self, is_enough: impl Fn(u64) -> bool) {
        let handed_over = self.handed_over.lock();
        drop(
            self.changed
                .wait_while(handed_over, |handed_over| !is_enough(*handed_over)),
        );
    }

    pub(crate) fn nudge(&self) {
        drop(self.handed_over.lock());
        self.changed.notify_all();
    }
}

/// A fence several programs have: a timeline of the processor, and memory with
/// a word that shows its value to programs. Whoever signals it writes both.
#[derive(Debug)]
pub struct SharedFence {
    pub timeline: SharedSignal,
    pub word: Backing,
    pub progress: Progress,
}

impl Shareable for SharedFence {
    const KIND: &'static str = "DxgkSharedSyncObject";
}

#[derive(Clone, Debug)]
pub(super) enum Reach {
    Own(Arc<Progress>),
    Shared(Arc<Held<SharedFence>>),
}

impl Reach {
    pub(super) fn with<R>(&self, read: impl FnOnce(&Progress) -> R) -> R {
        match self {
            Self::Own(progress) => read(progress),
            Self::Shared(held) => match held.get() {
                Some(shared) => read(&shared.progress),
                None => read(&Progress::new(u64::MAX)),
            },
        }
    }
}
