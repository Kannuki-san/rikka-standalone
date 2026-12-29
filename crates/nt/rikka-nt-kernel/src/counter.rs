use std::arch::x86_64::{__cpuid, __cpuid_count, __rdtscp, _mm_lfence, _rdtsc};
use std::fs;
use std::sync::OnceLock;
use std::time::Duration;

use rikka_nt_processor::CounterReading;
use rustix::time::{ClockId, clock_gettime};

use crate::processor::abilities;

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

#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    pub(crate) reference: ReferencePage,
    reading: CounterReading,
}

impl Clock {
    pub(crate) fn bypass(&self) -> u8 {
        const IS_ON: u8 = 1 << 0;
        const HAS_REFERENCE_PAGE: u8 = 1 << 1;
        IS_ON | HAS_REFERENCE_PAGE | self.reading.bypass()
    }
}

static CLOCK: OnceLock<Clock> = OnceLock::new();

fn cycles(reading: CounterReading) -> u64 {
    match reading {
        CounterReading::Numbered => {
            let mut processor = 0;
            unsafe { __rdtscp(&mut processor) }
        }
        CounterReading::Fenced => unsafe {
            _mm_lfence();
            _rdtsc()
        },
    }
}

fn monotonic() -> i64 {
    let time = clock_gettime(ClockId::Monotonic);
    time.tv_sec * NANOSECONDS_PER_SECOND + time.tv_nsec
}

fn both() -> (u64, i64) {
    const TRIES: usize = 16;
    let reading = abilities().counter;
    let tries = (0..TRIES).map(|_| {
        let before = cycles(reading);
        let clock = monotonic();
        let after = cycles(reading);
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

pub(crate) fn start() -> Option<Clock> {
    const SOURCE: &str = "/sys/devices/system/clocksource/clocksource0/current_clocksource";
    let is_trusted = fs::read_to_string(SOURCE).is_ok_and(|name| name.trim() == "tsc");
    if !is_trusted {
        return None;
    }
    let scale = (u128::from(FREQUENCY) << 64) / u128::from(cycles_per_second().max(1));
    let scale = u64::try_from(scale).ok()?;
    let (cycles, clock) = both();
    let scaled = ((u128::from(cycles) * u128::from(scale)) >> 64) as i64;
    let clock = Clock {
        reference: ReferencePage {
            sequence: 1,
            reserved: 0,
            scale,
            offset: clock / NANOSECONDS_PER_COUNT - scaled,
        },
        reading: abilities().counter,
    };
    Some(*CLOCK.get_or_init(|| clock))
}

pub(crate) fn cycles_a_second() -> u64 {
    static MEASURED: OnceLock<u64> = OnceLock::new();
    match CLOCK.get() {
        Some(clock) => {
            ((u128::from(FREQUENCY) << 64) / u128::from(clock.reference.scale.max(1))) as u64
        }
        None => *MEASURED.get_or_init(cycles_per_second),
    }
}

pub(crate) fn value() -> i64 {
    match CLOCK.get() {
        Some(Clock { reference, reading }) => {
            let scaled = (u128::from(cycles(*reading)) * u128::from(reference.scale)) >> 64;
            scaled as i64 + reference.offset
        }
        None => monotonic() / NANOSECONDS_PER_COUNT,
    }
}

pub(crate) fn value_at(nanoseconds: u64) -> i64 {
    let (now, clock) = (value(), monotonic());
    now + (nanoseconds as i64 - clock) / NANOSECONDS_PER_COUNT
}
