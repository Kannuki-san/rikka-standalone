use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::heap::Private;
use crate::lock::{Condvar, Mutex};

type Job = Box<dyn FnOnce() + Send>;

const PATIENCE: Duration = Duration::from_secs(1);

/// The queue of a thread that works for other processes.
#[derive(Default)]
pub struct Worker {
    jobs: Mutex<VecDeque<Job>>,
    arrived: Condvar,
    is_gone: AtomicBool,
}

struct Answer<T> {
    value: Mutex<Option<T>>,
    given: Condvar,
}

impl Worker {
    /// Starts the thread, in the process that is to do the work.
    pub fn start(name: &str) -> std::io::Result<Arc<Self>> {
        let worker = {
            let _shared = Private::leave();
            Arc::new(Self::default())
        };
        let served = worker.clone();
        crate::spawn(
            std::thread::Builder::new().name(name.to_owned()),
            move || {
                loop {
                    let is_idle = |jobs: &mut VecDeque<Job>| jobs.is_empty();
                    let job = served
                        .arrived
                        .wait_while(served.jobs.lock(), is_idle)
                        .pop_front();
                    if let Some(job) = job {
                        job();
                    }
                }
            },
        )?;
        Ok(worker)
    }

    /// Notes that the process has ended, so that nobody waits for it.
    pub fn retire(&self) {
        self.is_gone.store(true, Ordering::Release);
        self.jobs.lock().clear();
    }

    /// Lets the thread do something when it gets to it.
    pub fn post(&self, job: impl FnOnce() + Send + 'static) {
        let _shared = Private::leave();
        self.jobs.lock().push_back(Box::new(job));
        self.arrived.notify_one();
    }

    /// Lets the thread do something and waits for what comes of it; nothing
    /// does when the process ends before.
    pub fn run<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let answer = {
            let _shared = Private::leave();
            Arc::new(Answer {
                value: Mutex::new(None),
                given: Condvar::new(),
            })
        };
        let to = answer.clone();
        self.post(move || {
            let made = job();
            *to.value.lock() = Some(made);
            to.given.notify_one();
        });
        let mut value = answer.value.lock();
        loop {
            if let Some(value) = value.take() {
                return Some(value);
            }
            if self.is_gone.load(Ordering::Acquire) {
                return None;
            }
            (value, _) = answer.given.wait_timeout(value, PATIENCE);
        }
    }
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Worker").finish_non_exhaustive()
    }
}
