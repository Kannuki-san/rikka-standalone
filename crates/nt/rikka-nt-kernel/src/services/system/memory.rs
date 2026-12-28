use std::fs;

use rikka_nt_abi::memory::PAGE_SIZE;

use crate::services::Fields;

struct Counts(String);

impl Counts {
    fn read(path: &str) -> Self {
        Self(fs::read_to_string(path).unwrap_or_default())
    }

    fn pages(&self, name: &str) -> u64 {
        const KILO: u64 = 1024;
        self.number(name) * KILO / PAGE_SIZE as u64
    }

    fn number(&self, name: &str) -> u64 {
        self.0
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix(name)?;
                rest.trim_start_matches(':')
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .unwrap_or_default()
    }
}

pub(super) struct Usage {
    pub(super) total: u64,
    pub(super) available: u64,
    pub(super) committed: u64,
    pub(super) limit: u64,
    cached: u64,
    swap_total: u64,
    swap_used: u64,
}

impl Usage {
    pub(super) fn now() -> Self {
        let counts = Counts::read("/proc/meminfo");
        let total = counts.pages("MemTotal");
        let swap_total = counts.pages("SwapTotal");
        let available = counts.pages("MemAvailable");
        let swap_used = swap_total - counts.pages("SwapFree").min(swap_total);
        Self {
            total,
            available,
            committed: total - available.min(total) + swap_used,
            limit: total + swap_total,
            cached: counts.pages("Cached"),
            swap_total,
            swap_used,
        }
    }
}

pub(crate) fn available_memory() -> (u64, u64) {
    let usage = Usage::now();
    let bytes = |pages: u64| pages * PAGE_SIZE as u64;
    (bytes(usage.available), bytes(usage.total))
}

pub(in crate::services) fn partition(node: u32) -> Fields {
    const LEN: usize = 0xf0;
    const HIGHEST_LIMIT_AT: usize = 0xd8;
    const USUAL_PRIORITY: usize = 5;
    const PRIORITIES: usize = 8;
    let usage = Usage::now();
    let free = Counts::read("/proc/meminfo").pages("MemFree");
    let standby = usage.available.saturating_sub(free);
    let fields = Fields::default()
        .half(0)
        .half(node)
        .half(u32::MAX)
        .half(1)
        .word(usage.available)
        .word(usage.committed)
        .word(usage.limit)
        .word(usage.committed)
        .word(usage.total)
        .word(free + standby)
        .word(0)
        .word(free)
        .word(standby);
    let by_priority = |fields: Fields, priority| {
        fields.word(if priority == USUAL_PRIORITY {
            standby
        } else {
            0
        })
    };
    (0..PRIORITIES)
        .fold(fields, by_priority)
        .until(HIGHEST_LIMIT_AT)
        .word(usage.limit)
        .until(LEN)
}

pub(super) fn performance() -> Fields {
    const LEN: usize = 0x158;
    const POOL_AT: usize = 0x70;
    const CACHE_AT: usize = 0xa4;
    const SWITCHES_AT: usize = 0x118;
    const TICKS_PER_BEAT: u64 = 100_000;
    let usage = Usage::now();
    let events = Counts::read("/proc/vmstat");
    let processors = Counts::read("/proc/stat");
    let idle = processors
        .0
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(4)?.parse::<u64>().ok())
        .unwrap_or_default();
    Fields::default()
        .word(idle * TICKS_PER_BEAT)
        .word(events.number("pgpgin ") * 1024)
        .word(events.number("pgpgout ") * 1024)
        .word(0)
        .half(events.number("pgpgin ") as u32)
        .half(events.number("pgpgout ") as u32)
        .half(0)
        .half(usage.available as u32)
        .half(usage.committed as u32)
        .half(usage.limit as u32)
        .half(usage.committed as u32)
        .half(events.number("pgfault ") as u32)
        .half(0)
        .half(0)
        .half(0)
        .half(0)
        .half(events.number("pgmajfault ") as u32)
        .half(events.number("pgmajfault ") as u32)
        .until(POOL_AT)
        .half(Counts::read("/proc/meminfo").pages("SReclaimable") as u32)
        .half(Counts::read("/proc/meminfo").pages("SUnreclaim") as u32)
        .until(CACHE_AT)
        .half(usage.cached as u32)
        .until(SWITCHES_AT)
        .half(processors.number("ctxt ") as u32)
        .until(LEN)
}

pub(super) fn basic_performance() -> Fields {
    let usage = Usage::now();
    Fields::default()
        .word(usage.available)
        .word(usage.committed)
        .word(usage.limit)
        .word(usage.committed)
}

pub(super) fn usage() -> Fields {
    let usage = Usage::now();
    let page = PAGE_SIZE as u64;
    Fields::default()
        .word(usage.total * page)
        .word(usage.available * page)
        .word(usage.available * page)
        .word(usage.committed * page)
        .word(0)
        .word(usage.limit * page)
        .word(usage.committed * page)
}

pub(super) fn file_cache() -> Fields {
    let size = Usage::now().cached * PAGE_SIZE as u64;
    Fields::default()
        .word(size)
        .word(size)
        .half(0)
        .word(0)
        .word(0)
        .word(size)
        .word(size)
        .half(0)
        .half(0)
}

pub(super) fn page_file(at: u64) -> Option<Fields> {
    const HEADER_LEN: u64 = 0x20;
    const NAME: &str = "\\??\\C:\\pagefile.sys";
    let usage = Usage::now();
    if usage.swap_total == 0 {
        return None;
    }
    let len = NAME.len() as u16 * 2;
    let fields = Fields::default()
        .half(0)
        .half(usage.swap_total as u32)
        .half(usage.swap_used as u32)
        .half(usage.swap_used as u32)
        .short(len)
        .short(len + 2)
        .word(at + HEADER_LEN);
    let units = NAME.encode_utf16().chain([0]);
    Some(units.fold(fields, Fields::short))
}
