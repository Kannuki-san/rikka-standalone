use std::time::Duration;

use rikka_sync::{Condvar, Mutex};

const EXIT_PATIENCE: Duration = Duration::from_secs(2);

static OPEN: Mutex<usize> = Mutex::new(0);
static CLOSED: Condvar = Condvar::new();

pub(super) struct Visit(());

impl Visit {
    pub(super) fn begin() -> Visit {
        *OPEN.lock() += 1;
        Visit(())
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        *OPEN.lock() -= 1;
        CLOSED.notify_all();
    }
}

/// Waits until every session that was closed or dropped has told Discord so, or two seconds.
///
/// A process that exits without it leaves the person shown as online and in their call.
pub fn wait_for_closed_sessions() {
    let (open, waited) = CLOSED.wait_timeout_while(OPEN.lock(), EXIT_PATIENCE, |open| *open > 0);
    if waited.timed_out() {
        tracing::debug!("{} Discord sessions did not close in time", *open);
    }
}
