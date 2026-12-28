use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rikka_net::CancelToken;
use rikka_sync::Mutex;
use rikka_worker::{Observable, Stop};

use crate::error::{Error, Result};

const PUBLISH_INTERVAL: Duration = Duration::from_millis(100);

/// What an installation is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Reads what there is to do.
    Preparing,
    Copying,
    /// Waits until everything is on the disk.
    Finishing,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    /// The identifier of the base that is there now.
    Finished(String),
    Failed(Arc<Error>),
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    /// How many bytes are there, and how many there will be.
    pub done: u64,
    pub total: u64,
    pub remaining: Option<Duration>,
    pub outcome: Option<Outcome>,
}

impl Status {
    pub(crate) const FIRST: Self = Self {
        phase: Phase::Preparing,
        done: 0,
        total: 0,
        remaining: None,
        outcome: None,
    };

    #[must_use]
    pub fn fraction(&self) -> Option<f64> {
        (self.total > 0).then_some(self.done as f64 / self.total as f64)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Cancel(pub(crate) CancelToken);

impl Stop for Cancel {
    fn stop(&self) {
        self.0.cancel();
    }
}

#[derive(Debug)]
pub(crate) struct Progress {
    status: Observable<Status>,
    cancel: Cancel,
    done: AtomicU64,
    found: AtomicU64,
    copying: Mutex<Option<Copying>>,
}

#[derive(Clone, Copy, Debug)]
struct Copying {
    since: Instant,
    published: Instant,
    total: u64,
}

impl Progress {
    pub(crate) fn new(status: Observable<Status>, cancel: Cancel) -> Self {
        Self {
            status,
            cancel,
            done: AtomicU64::new(0),
            found: AtomicU64::new(0),
            copying: Mutex::new(None),
        }
    }

    pub(crate) fn begin_copying(&self, total: u64) {
        let now = Instant::now();
        *self.copying.lock() = Some(Copying {
            since: now,
            published: now,
            total,
        });
        self.status.set(Status {
            phase: Phase::Copying,
            total,
            ..Status::FIRST
        });
    }

    pub(crate) fn begin_finishing(&self) {
        self.status.modify(|status| {
            status.phase = Phase::Finishing;
            status.done = status.total;
            status.remaining = None;
            true
        });
    }

    pub(crate) fn cancel_token(&self) -> CancelToken {
        self.cancel.0.clone()
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.cancel.0.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn add_found(&self, bytes: u64) {
        self.found.fetch_add(bytes, Ordering::Relaxed);
        self.add(bytes);
    }

    pub(crate) fn add(&self, bytes: u64) {
        let done = self.done.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let Some(mut copying) = self.copying.try_lock() else {
            return;
        };
        let now = Instant::now();
        let Some(copying) = copying
            .as_mut()
            .filter(|copying| now - copying.published >= PUBLISH_INTERVAL)
        else {
            return;
        };
        copying.published = now;
        let Copying { since, total, .. } = *copying;
        let copied = done - self.found.load(Ordering::Relaxed).min(done);
        let left = total.saturating_sub(done);
        let remaining = (copied > 0).then(|| (now - since).mul_f64(left as f64 / copied as f64));
        self.status.set(Status {
            phase: Phase::Copying,
            done: done.min(total),
            total,
            remaining,
            outcome: None,
        });
    }

    pub(crate) fn finish(&self, outcome: Outcome) {
        self.status.modify(|status| {
            status.outcome = Some(outcome);
            true
        });
    }
}
