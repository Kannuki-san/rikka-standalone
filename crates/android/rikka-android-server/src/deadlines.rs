use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rikka_sync::{Condvar, Mutex};

use crate::System;

const THREAD: &str = "rikka-android-deadlines";

type Deed = Box<dyn FnOnce(&System) + Send>;

#[derive(Default)]
pub(crate) struct Deadlines {
    deeds: Mutex<Vec<(Instant, Deed)>>,
    changed: Condvar,
}

impl std::fmt::Debug for Deadlines {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Deadlines").finish_non_exhaustive()
    }
}

impl Deadlines {
    fn take_due(&self) -> Vec<Deed> {
        let mut deeds = self.deeds.lock();
        loop {
            let now = Instant::now();
            let due: Vec<_> = deeds.extract_if(.., |(at, _)| *at <= now).collect();
            if !due.is_empty() {
                return due.into_iter().map(|(_, deed)| deed).collect();
            }
            deeds = match deeds.iter().map(|(at, _)| *at).min() {
                Some(next) => self.changed.wait_timeout(deeds, next - now).0,
                None => self.changed.wait(deeds),
            };
        }
    }
}

impl System {
    pub(crate) fn after(&self, patience: Duration, deed: impl FnOnce(&Self) + Send + 'static) {
        let at = Instant::now() + patience;
        self.deadlines.deeds.lock().push((at, Box::new(deed)));
        self.deadlines.changed.notify_all();
    }

    pub(crate) fn serve_deadlines(self: &Arc<Self>) -> std::io::Result<()> {
        let deadlines = Arc::clone(&self.deadlines);
        let system = Arc::downgrade(self);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                loop {
                    let due = deadlines.take_due();
                    let Some(system) = system.upgrade() else {
                        return;
                    };
                    due.into_iter().for_each(|deed| deed(&system));
                }
            })
            .map(drop)
    }
}
