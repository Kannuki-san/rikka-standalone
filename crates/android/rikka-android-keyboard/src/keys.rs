use std::collections::BTreeMap;
use std::sync::LazyLock;

const NUMBERS: &str = include_str!("../data/keys.txt");
const NAMES: &str = include_str!("../data/names.txt");

static KEY_CODES: LazyLock<BTreeMap<u32, i32>> = LazyLock::new(|| {
    let pairs = NUMBERS.lines().filter_map(|line| line.split_once(' '));
    pairs
        .filter_map(|(linux, android)| Some((linux.parse().ok()?, android.parse().ok()?)))
        .collect()
});

static NAMED: LazyLock<BTreeMap<&str, i32>> = LazyLock::new(|| {
    let pairs = NAMES.lines().filter_map(|line| line.split_once(' '));
    pairs
        .filter_map(|(name, code)| Some((name, code.parse().ok()?)))
        .collect()
});

/// The number Android has for a key of Linux.
#[must_use]
pub fn key_code(linux: u32) -> Option<i32> {
    KEY_CODES.get(&linux).copied()
}

pub(crate) fn all_keys() -> impl Iterator<Item = (u32, i32)> {
    KEY_CODES.iter().map(|(linux, android)| (*linux, *android))
}

pub(crate) fn named(name: &str) -> Option<i32> {
    NAMED.get(name).copied()
}
