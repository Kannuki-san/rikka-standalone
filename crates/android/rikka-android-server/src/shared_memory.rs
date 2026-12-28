use std::io;
use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, SealFlags};

const NAME: &str = "ApplicationSharedMemory";
/// More than any release has needed, for what is not set has to read as zero.
const LEN: usize = 64 * 1024;
const FEATURES_AT: usize = 16;
const MOST_FEATURES: usize = 512;
const NO_NETWORK_TIME: i64 = -1;
const NOT_UPGRADING: i32 = 0;
const UNAVAILABLE: i32 = i32::MIN;

/// The features Android itself knows.
const KNOWN_FEATURES: &str = include_str!("../data/features.txt");

/// The number Java makes of a text.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit.into())
    })
}

/// Memory in which every app finds what does not change while it runs, so that
/// it need not ask.
pub(crate) fn application_shared_memory(
    features: &[(&str, i32)],
    animation_scale: f32,
) -> io::Result<OwnedFd> {
    let mut memory = vec![0; LEN];
    memory[..8].copy_from_slice(&NO_NETWORK_TIME.to_le_bytes());
    memory[8..12].copy_from_slice(&animation_scale.to_le_bytes());
    memory[12..16].copy_from_slice(&NOT_UPGRADING.to_le_bytes());
    let mut known: Vec<_> = KNOWN_FEATURES.lines().collect();
    known.sort_by_key(|name| java_hash(name));
    for (index, known) in known.iter().enumerate() {
        let version = features.iter().find(|(name, _)| name == known);
        let version = version.map_or(UNAVAILABLE, |(_, version)| *version);
        let at = FEATURES_AT + index * size_of::<i32>();
        memory[at..at + size_of::<i32>()].copy_from_slice(&version.to_le_bytes());
    }
    let at = FEATURES_AT + MOST_FEATURES * size_of::<i32>();
    memory[at..at + size_of::<i64>()].copy_from_slice(&(known.len() as i64).to_le_bytes());
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let file = rustix::fs::memfd_create(NAME, flags)?;
    rustix::io::write(&file, &memory)?;
    rustix::fs::fcntl_add_seals(
        &file,
        SealFlags::SHRINK | SealFlags::GROW | SealFlags::FUTURE_WRITE,
    )?;
    Ok(file)
}
