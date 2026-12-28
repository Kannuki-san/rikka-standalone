use std::fs;

use rikka_arm64::{Cpu, Op, decode};

use crate::pages;

const MOST_CALLS: usize = 32;
const STACK_WORDS: u64 = 2048;

struct Mapping<'a> {
    start: u64,
    end: u64,
    offset: u64,
    path: &'a str,
}

fn mappings(text: &str) -> Vec<Mapping<'_>> {
    let mapping = |line| {
        let mut parts = str::split_whitespace(line);
        let (start, end) = parts.next()?.split_once('-')?;
        let number = |text| u64::from_str_radix(text, 16).ok();
        Some(Mapping {
            start: number(start)?,
            end: number(end)?,
            offset: number(parts.nth(1)?)?,
            path: parts.nth(2).unwrap_or(""),
        })
    };
    text.lines().filter_map(mapping).collect()
}

fn describe(mappings: &[Mapping<'_>], address: u64) -> String {
    let mapping = mappings
        .iter()
        .find(|mapping| (mapping.start..mapping.end).contains(&address));
    match mapping {
        Some(mapping) => {
            let offset = address - mapping.start + mapping.offset;
            format!("{address:#x} {} {offset:#x}", mapping.path)
        }
        None => format!("{address:#x}"),
    }
}

fn is_return(address: u64) -> bool {
    const LEN: u64 = 4;
    let before = address.wrapping_sub(LEN);
    address.is_multiple_of(LEN)
        && pages::contain(before)
        && matches!(
            decode(unsafe { (before as *const u32).read() }),
            Op::Branch { links: true, .. } | Op::BranchTo { links: true, .. }
        )
}

pub(crate) fn report(cpu: &Cpu, signal: i32, address: u64) {
    let text = fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mappings = mappings(&text);
    let is_there = |at: u64| {
        let mut mappings = mappings.iter();
        mappings.any(|mapping| (mapping.start..mapping.end - 16).contains(&at))
    };
    tracing::error!(signal, "instructions for ARM64 crashed at {address:#x}");
    for (row, registers) in cpu.x.chunks(4).enumerate() {
        tracing::error!("x{:<2} {registers:016x?}", row * 4);
    }
    let stack = cpu.x[Cpu::STACK] & !15;
    let words = (0..STACK_WORDS).map(|index| stack + index * 8);
    let words = words.take_while(|at| is_there(*at));
    let returns = words
        .map(|at| unsafe { (at as *const u64).read() })
        .filter(|word| is_return(*word));
    for call in [cpu.pc, cpu.x[30]]
        .into_iter()
        .chain(returns)
        .take(MOST_CALLS)
    {
        tracing::error!("  {}", describe(&mappings, call));
    }
}
