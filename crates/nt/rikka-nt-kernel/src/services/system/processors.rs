use rikka_nt_abi::NtStatus;

use crate::cpu::User;
use crate::services::Fields;
use crate::services::arguments::Reply;
use crate::topology::{Cache, Topology};

const CORE: u32 = 0;
const NUMA_NODE: u32 = 1;
const CACHE: u32 = 2;
const PACKAGE: u32 = 3;
const GROUP: u32 = 4;
const DIE: u32 = 5;
const NUMA_NODE_EXTENDED: u32 = 6;
const MODULE: u32 = 7;
const EVERY_RELATION: u32 = 0xffff;

const SHARES_CORE: u8 = 1;
const TICKS_PER_BEAT: u64 = 100_000;

fn beats() -> Vec<Vec<u64>> {
    let text = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    text.lines()
        .filter(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|rest| rest.starts_with(|digit: char| digit.is_ascii_digit()))
        })
        .map(|line| {
            line.split_whitespace()
                .skip(1)
                .filter_map(|word| word.parse().ok())
                .collect()
        })
        .collect()
}

pub(super) fn performance() -> Fields {
    beats().iter().fold(Fields::default(), |fields, beats| {
        let ticks = |index: usize| beats.get(index).copied().unwrap_or_default() * TICKS_PER_BEAT;
        let idle = ticks(3) + ticks(4);
        fields
            .word(idle)
            .word(ticks(2) + ticks(5) + ticks(6) + idle)
            .word(ticks(0) + ticks(1))
            .word(ticks(6))
            .word(ticks(5))
            .half(0)
            .half(0)
    })
}

pub(super) fn cycles_per_tick() -> u64 {
    const KILOHERTZ_PER_TICK: u64 = 10_000;
    std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
        .or_else(|_| {
            std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
        })
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map_or(300, |kilohertz| kilohertz / KILOHERTZ_PER_TICK)
}

pub(super) fn idle_cycles() -> Fields {
    let rate = cycles_per_tick();
    beats().iter().fold(Fields::default(), |fields, beats| {
        let idle = beats.get(3).copied().unwrap_or_default();
        fields.word(idle * TICKS_PER_BEAT * rate)
    })
}

pub(super) fn cycles() -> Fields {
    let rate = cycles_per_tick();
    beats().iter().fold(Fields::default(), |fields, beats| {
        fields.word(beats.iter().sum::<u64>() * TICKS_PER_BEAT * rate)
    })
}

pub(super) fn brand(to: User<u8>, len: u32, returned: User<u32>) -> Reply {
    let mut name = Vec::new();
    for leaf in 0x8000_0002..=0x8000_0004u32 {
        let part = std::arch::x86_64::__cpuid(leaf);
        for register in [part.eax, part.ebx, part.ecx, part.edx] {
            name.extend(register.to_le_bytes());
        }
    }
    name.push(0);
    Fields::default().bytes(&name).reply(to, len, returned)
}

pub(super) fn relations() -> Fields {
    let topology = Topology::current();
    let mut fields = Fields::default();
    for &core in &topology.cores {
        let shares = u8::from(core.count_ones() > 1);
        fields = fields.word(core).half(CORE).word(shares.into()).word(0);
    }
    fields = fields
        .word(topology.processors)
        .half(NUMA_NODE)
        .word(0)
        .word(0);
    for shared in &topology.caches {
        fields = fields
            .word(shared.processors)
            .half(CACHE)
            .half(0)
            .byte(shared.level)
            .byte(shared.associativity)
            .short(shared.line_size)
            .half(shared.size)
            .half(shared.kind as u32)
            .half(0);
    }
    for &package in &topology.packages {
        fields = fields.word(package).half(PACKAGE).word(0).word(0);
    }
    fields
}

pub(super) fn sets() -> Fields {
    const LEN: u32 = 0x20;
    const FIRST_ID: u32 = 0x100;
    const LAST_CACHE_LEVEL: u8 = 3;
    let topology = Topology::current();
    let first_of = |mask: u64| mask.trailing_zeros() as u8;
    (0..64u32)
        .filter(|index| topology.processors & 1 << index != 0)
        .fold(Fields::default(), |fields, index| {
            let holds = |mask: &&u64| **mask & 1 << index != 0;
            let core = topology.cores.iter().find(holds).copied();
            let cache = topology
                .caches
                .iter()
                .find(|cache| cache.level == LAST_CACHE_LEVEL && cache.processors & 1 << index != 0)
                .map_or(topology.processors, |cache| cache.processors);
            fields
                .half(LEN)
                .half(0)
                .half(FIRST_ID + index)
                .short(0)
                .byte(index as u8)
                .byte(first_of(core.unwrap_or(1 << index)))
                .byte(first_of(cache))
                .byte(0)
                .byte(topology.efficiency(1 << index))
                .byte(0)
                .half(0)
                .word(0)
        })
}

fn zeros(mut fields: Fields, count: usize) -> Fields {
    for _ in 0..count {
        fields = fields.byte(0);
    }
    fields
}

fn affinity(fields: Fields, mask: u64) -> Fields {
    fields.word(mask).word(0)
}

fn processors(fields: Fields, relation: u32, mask: u64) -> Fields {
    let flags = if relation == CORE && mask.count_ones() > 1 {
        SHARES_CORE
    } else {
        0
    };
    let efficiency = if relation == CORE {
        Topology::current().efficiency(mask)
    } else {
        0
    };
    let fields = fields.half(relation).half(48).byte(flags).byte(efficiency);
    affinity(zeros(fields, 20).short(1), mask)
}

fn node(fields: Fields, relation: u32, mask: u64) -> Fields {
    let fields = fields.half(relation).half(48).half(0);
    affinity(zeros(fields, 18).short(1), mask)
}

fn cache(fields: Fields, cache: &Cache) -> Fields {
    let fields = fields
        .half(CACHE)
        .half(56)
        .byte(cache.level)
        .byte(cache.associativity)
        .short(cache.line_size)
        .half(cache.size)
        .half(cache.kind as u32);
    affinity(zeros(fields, 18).short(1), cache.processors)
}

fn group(fields: Fields, topology: &Topology) -> Fields {
    let count = topology.processor_count() as u8;
    let fields = fields.half(GROUP).half(80).short(1).short(1);
    let fields = zeros(fields, 20).byte(count).byte(count);
    zeros(fields, 38).word(topology.processors)
}

pub(super) fn query(
    from: User<u32>,
    from_len: u32,
    to: User<u8>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    if from_len < 4 {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let wanted = from.read()?;
    let is_wanted = |relation: u32| wanted == relation || wanted == EVERY_RELATION;
    let topology = Topology::current();
    let mut fields = Fields::default();
    if is_wanted(CORE) {
        for &core in &topology.cores {
            fields = processors(fields, CORE, core);
        }
    }
    for relation in [NUMA_NODE, NUMA_NODE_EXTENDED] {
        if wanted == relation || relation == NUMA_NODE && wanted == EVERY_RELATION {
            fields = node(fields, NUMA_NODE, topology.processors);
        }
    }
    if is_wanted(CACHE) {
        for shared in &topology.caches {
            fields = cache(fields, shared);
        }
    }
    for relation in [PACKAGE, DIE, MODULE] {
        if is_wanted(relation) {
            for &package in &topology.packages {
                fields = processors(fields, relation, package);
            }
        }
    }
    if is_wanted(GROUP) {
        fields = group(fields, topology);
    }
    fields.reply(to, len, returned)
}
