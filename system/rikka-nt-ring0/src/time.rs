use core::arch::x86_64::_rdtsc;
use core::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_ring0_abi::Boot;

pub(crate) const TICK: u64 = 156_250;
const TICKS_PER_MILLISECOND: u128 = 10_000;

static COUNTER_RATE: AtomicU64 = AtomicU64::new(1);
static INTERRUPT_TIME: AtomicU64 = AtomicU64::new(0);
static SYSTEM_TIME: AtomicU64 = AtomicU64::new(0);
static COUNTER_AT_START: AtomicU64 = AtomicU64::new(0);

pub(crate) fn begin(boot: &Boot) {
    COUNTER_AT_START.store(counter(), Ordering::Relaxed);
    COUNTER_RATE.store(boot.counter_rate, Ordering::Relaxed);
    INTERRUPT_TIME.store(boot.interrupt_time, Ordering::Relaxed);
    SYSTEM_TIME.store(boot.system_time, Ordering::Relaxed);
}

pub(crate) fn counter() -> u64 {
    unsafe { _rdtsc() }
}

fn since_start() -> u64 {
    let passed = counter().saturating_sub(COUNTER_AT_START.load(Ordering::Relaxed));
    let rate = COUNTER_RATE.load(Ordering::Relaxed);
    (u128::from(passed) * TICKS_PER_MILLISECOND / u128::from(rate)) as u64
}

pub(crate) fn interrupt_time() -> u64 {
    INTERRUPT_TIME.load(Ordering::Relaxed) + since_start()
}

pub(crate) fn system_time() -> u64 {
    SYSTEM_TIME.load(Ordering::Relaxed) + since_start()
}

pub(crate) fn counter_at(interrupt_time: u64) -> u64 {
    let after = interrupt_time.saturating_sub(INTERRUPT_TIME.load(Ordering::Relaxed));
    let rate = COUNTER_RATE.load(Ordering::Relaxed);
    let passed = u128::from(after) * u128::from(rate) / TICKS_PER_MILLISECOND;
    COUNTER_AT_START.load(Ordering::Relaxed) + passed as u64 + 1
}

pub(crate) fn due(timeout: i64) -> u64 {
    if timeout < 0 {
        interrupt_time().saturating_add(timeout.unsigned_abs())
    } else {
        let left = (timeout as u64).saturating_sub(system_time());
        interrupt_time().saturating_add(left)
    }
}
