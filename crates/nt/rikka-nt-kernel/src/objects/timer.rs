use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Condvar, Mutex};

use super::sync::{Event, Waitable};
use crate::shared_data::{monotonic_nanoseconds, system_time};
use crate::thread::{Apc, Thread};

#[derive(Clone, Debug)]
pub(crate) struct Caller {
    pub(crate) thread: Arc<Thread>,
    pub(crate) routine: u64,
    pub(crate) context: u64,
}

#[derive(Clone, Debug, Default)]
struct Setting {
    caller: Option<Caller>,
    generation: u64,
    due: Option<u64>,
    period: u64,
}

#[derive(Debug)]
pub(crate) struct Timer {
    signal: Event,
    setting: Mutex<Setting>,
}

#[derive(Debug)]
struct Due {
    at: u64,
    generation: u64,
    timer: Weak<Timer>,
}

impl PartialEq for Due {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
    }
}

impl Eq for Due {}

impl PartialOrd for Due {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Due {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.at.cmp(&other.at)
    }
}

#[derive(Debug, Default)]
struct Queue {
    due: Mutex<BinaryHeap<Reverse<Due>>>,
    changed: Condvar,
}

impl Queue {
    fn shared() -> Result<&'static Self, NtStatus> {
        static SHARED: OnceLock<Option<Arc<Queue>>> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let queue = Arc::new(Self::default());
                let running = queue.clone();
                rikka_nt_shared::spawn(
                    std::thread::Builder::new().name("rikka-nt-timers".into()),
                    move || running.run(),
                )
                .inspect_err(|error| tracing::error!("failed to start timers: {error}"))
                .ok()
                .map(|_| queue)
            })
            .as_deref()
            .ok_or(NtStatus::INSUFFICIENT_RESOURCES)
    }

    fn push(&self, due: Due) {
        self.due.lock().push(Reverse(due));
        self.changed.notify_one();
    }

    fn run(&self) {
        let mut queue = self.due.lock();
        loop {
            let now = monotonic_nanoseconds();
            let Some(Reverse(next)) = queue.peek() else {
                queue = self.changed.wait(queue);
                continue;
            };
            if next.at > now {
                let wait = Duration::from_nanos(next.at - now);
                (queue, _) = self.changed.wait_timeout(queue, wait);
                continue;
            }
            if let Some(Reverse(due)) = queue.pop()
                && let Some(again) = due.fire()
            {
                queue.push(Reverse(again));
            }
        }
    }
}

impl Due {
    fn fire(self) -> Option<Self> {
        let timer = self.timer.upgrade()?;
        let mut setting = timer.setting.lock();
        if setting.generation != self.generation {
            return None;
        }
        if let Err(status) = timer.signal.set() {
            tracing::error!(%status, "failed to signal timer");
        }
        if let Some(caller) = &setting.caller {
            let now = system_time() as u64;
            let _ = caller.thread.queue_apc(Apc::new(
                caller.routine,
                [caller.context, now & 0xffff_ffff, now >> 32],
            ));
        }
        if setting.period == 0 {
            setting.due = None;
            return None;
        }
        let at = self.at + setting.period;
        setting.due = Some(at);
        drop(setting);
        Some(Self { at, ..self })
    }
}

impl Timer {
    pub(crate) fn new(is_manual: bool) -> Arc<Self> {
        Arc::new(Self {
            signal: Event::new(is_manual, false),
            setting: Mutex::default(),
        })
    }

    pub(crate) fn set(
        self: &Arc<Self>,
        at: u64,
        period: u64,
        caller: Option<Caller>,
    ) -> Result<bool, NtStatus> {
        let queue = Queue::shared()?;
        self.signal.reset()?;
        let mut setting = self.setting.lock();
        let was_set = setting.due.is_some();
        setting.generation += 1;
        setting.due = Some(at);
        setting.period = period;
        setting.caller = caller;
        let generation = setting.generation;
        drop(setting);
        queue.push(Due {
            at,
            generation,
            timer: Arc::downgrade(self),
        });
        Ok(was_set)
    }

    pub(crate) fn cancel(&self) -> bool {
        let mut setting = self.setting.lock();
        setting.generation += 1;
        setting.due.take().is_some()
    }

    pub(crate) fn state(&self) -> Result<(u64, bool), NtStatus> {
        let due = self.setting.lock().due.unwrap_or_default();
        let (_, is_signaled) = self.signal.state()?;
        Ok((due.saturating_sub(monotonic_nanoseconds()), is_signaled))
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        self.signal.waitable()
    }
}
