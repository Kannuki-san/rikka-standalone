use std::arch::x86_64::{__cpuid, __cpuid_count, __rdtscp};
use std::fs;
use std::sync::OnceLock;
use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

pub(crate) const FREQUENCY: u64 = 10_000_000;
const NANOSECONDS_PER_COUNT: i64 = 100;
const NANOSECONDS_PER_SECOND: i64 = 1_000_000_000;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct ReferencePage {
    pub(crate) sequence: u32,
    reserved: u32,
    scale: u64,
    offset: i64,
}

static PAGE: OnceLock<ReferencePage> = OnceLock::new();

fn cycles() -> u64 {
    let mut processor = 0;
    unsafe { __rdtscp(&mut processor) }
}

fn monotonic() -> i64 {
    let time = clock_gettime(ClockId::Monotonic);
    time.tv_sec * NANOSECONDS_PER_SECOND + time.tv_nsec
}

fn both() -> (u64, i64) {
    const TRIES: usize = 16;
    let tries = (0..TRIES).map(|_| {
        let before = cycles();
        let clock = monotonic();
        let after = cycles();
        (after - before, before + (after - before) / 2, clock)
    });
    let best = tries.min_by_key(|(width, ..)| *width);
    best.map_or((0, 0), |(_, cycles, clock)| (cycles, clock))
}

fn cycles_per_second() -> u64 {
    const CRYSTAL: u32 = 0x15;
    const WATCHED: Duration = Duration::from_millis(10);
    if __cpuid(0).eax >= CRYSTAL {
        let told = __cpuid_count(CRYSTAL, 0);
        if told.eax != 0 && told.ebx != 0 && told.ecx != 0 {
            return u64::from(told.ecx) * u64::from(told.ebx) / u64::from(told.eax);
        }
    }
    let (first_cycles, first) = both();
    std::thread::sleep(WATCHED);
    let (last_cycles, last) = both();
    let passed = u128::from(last_cycles - first_cycles) * NANOSECONDS_PER_SECOND as u128;
    (passed / (last - first).max(1) as u128) as u64
}

pub(crate) fn start() -> Option<ReferencePage> {
    const CLOCK: &str = "/sys/devices/system/clocksource/clocksource0/current_clocksource";
    let is_trusted = fs::read_to_string(CLOCK).is_ok_and(|name| name.trim() == "tsc");
    if !is_trusted {
        return None;
    }
    let scale = (u128::from(FREQUENCY) << 64) / u128::from(cycles_per_second().max(1));
    let scale = u64::try_from(scale).ok()?;
    let (cycles, clock) = both();
    let scaled = ((u128::from(cycles) * u128::from(scale)) >> 64) as i64;
    let page = ReferencePage {
        sequence: 1,
        reserved: 0,
        scale,
        offset: clock / NANOSECONDS_PER_COUNT - scaled,
    };
    Some(*PAGE.get_or_init(|| page))
}

pub(crate) fn cycles_a_second() -> u64 {
    let page = PAGE.get();
    page.map_or_else(cycles_per_second, |page| {
        ((u128::from(FREQUENCY) << 64) / u128::from(page.scale.max(1))) as u64
    })
}

pub(crate) fn value() -> i64 {
    match PAGE.get() {
        Some(page) => {
            let scaled = (u128::from(cycles()) * u128::from(page.scale)) >> 64;
            scaled as i64 + page.offset
        }
        None => monotonic() / NANOSECONDS_PER_COUNT,
    }
}

pub(crate) fn value_at(nanoseconds: u64) -> i64 {
    let (now, clock) = (value(), monotonic());
    now + (nanoseconds as i64 - clock) / NANOSECONDS_PER_COUNT
}
