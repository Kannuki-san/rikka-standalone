use std::fs;

use rikka_arm64::Cpu;

use crate::pages;

const MOST_CALLS: usize = 24;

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
    let mut calls = vec![cpu.pc, cpu.x[30]];
    let mut frame = cpu.x[29];
    while calls.len() < MOST_CALLS && frame % 8 == 0 && is_there(frame) {
        let [next, back] = unsafe { (frame as *const [u64; 2]).read() };
        if next <= frame || !pages::contain(back) {
            break;
        }
        calls.push(back);
        frame = next;
    }
    for call in calls {
        tracing::error!("  {}", describe(&mappings, call));
    }
}
