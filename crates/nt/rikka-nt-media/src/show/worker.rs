use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    Deadline, Event, driver_functions, new_event, start_thread, wait_with_event,
};
use rikka_nt_shared::Mutex;

type Work = Box<dyn FnOnce() + Send>;

static WORK: Mutex<BTreeMap<u64, Work>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Order {
    Go,
    Halt,
    End,
}

#[derive(Debug)]
pub(super) struct Worker {
    order: Mutex<Order>,
    wake: Event,
    halted: Event,
    ended: Event,
}

fn routine() -> Result<u64, NtStatus> {
    static MADE: OnceLock<Result<u64, NtStatus>> = OnceLock::new();
    *MADE.get_or_init(|| Ok(driver_functions(function_table! { BringSamples => run, })?[0]))
}

fn run(number: u64) -> u32 {
    let work = WORK.lock().remove(&number);
    if let Some(work) = work {
        work();
    }
    0
}

fn set(event: &Event) {
    if let Err(status) = event.set() {
        tracing::warn!(%status, "failed to wake a thread");
    }
}

fn reset(event: &Event) {
    if let Err(status) = event.reset() {
        tracing::warn!(%status, "failed to clear an event");
    }
}

fn wait(event: &Event) {
    if let Err(status) = wait_with_event(&[], event, Deadline::Never) {
        tracing::warn!(%status, "failed to wait");
    }
}

impl Worker {
    pub(super) fn new() -> Result<Self, NtStatus> {
        let ended = new_event(true);
        ended.set()?;
        Ok(Self {
            order: Mutex::new(Order::End),
            wake: new_event(false),
            halted: new_event(true),
            ended,
        })
    }

    pub(super) fn start(&self, work: impl FnOnce() + Send + 'static) -> Result<(), NtStatus> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        *self.order.lock() = Order::Go;
        reset(&self.halted);
        reset(&self.ended);
        let number = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        WORK.lock().insert(number, Box::new(work));
        let started = routine().and_then(|routine| start_thread(routine, number));
        if started.is_err() {
            WORK.lock().remove(&number);
            self.finish();
        }
        started
    }

    pub(super) fn finish(&self) {
        *self.order.lock() = Order::End;
        set(&self.ended);
    }

    pub(super) fn order(&self) -> Order {
        *self.order.lock()
    }

    pub(super) fn is_running(&self) -> bool {
        self.order() != Order::End
    }

    pub(super) fn wake(&self) {
        set(&self.wake);
    }

    pub(super) fn wait(&self) {
        wait(&self.wake);
    }

    pub(super) fn halt(&self) {
        set(&self.halted);
        while self.order() == Order::Halt {
            self.wait();
        }
    }

    pub(super) fn tell(&self, order: Order) {
        *self.order.lock() = order;
        if order == Order::Halt {
            reset(&self.halted);
        }
        self.wake();
    }

    pub(super) fn wait_until_halted(&self) {
        if self.order() == Order::Halt {
            wait(&self.halted);
        }
    }

    pub(super) fn wait_until_ended(&self) {
        wait(&self.ended);
    }
}
