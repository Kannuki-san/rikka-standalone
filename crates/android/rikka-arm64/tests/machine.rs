use rikka_arm64::Translator;

use crate::state::{MEMORY, WINDOW, byte_at};

pub const HALT: u32 = 0xd440_0000;

#[derive(Debug, PartialEq, Eq)]
pub struct Chunk {
    pub offset: usize,
    pub bytes: [u8; 16],
}

fn map(address: u64, len: usize) -> &'static mut [u8] {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED_NOREPLACE;
    let protection = libc::PROT_READ | libc::PROT_WRITE;
    unsafe {
        let memory = libc::mmap(address as *mut _, len, protection, flags, -1, 0);
        assert_eq!(memory as u64, address);
        std::slice::from_raw_parts_mut(memory.cast(), len)
    }
}

pub struct Memory(pub &'static mut [u8]);

impl Memory {
    pub fn new() -> Self {
        let mut memory = Self(map(MEMORY, WINDOW));
        for (offset, byte) in memory.0.iter_mut().enumerate() {
            *byte = byte_at(offset);
        }
        memory
    }

    /// What is another than before, which is put back.
    pub fn changes(&mut self, original: &[u8]) -> Vec<Chunk> {
        const NEAR: usize = 1 << 12;
        if *self.0 == *original {
            return Vec::new();
        }
        let mut chunks = Vec::new();
        for (at, (now, before)) in self
            .0
            .chunks_mut(NEAR)
            .zip(original.chunks(NEAR))
            .enumerate()
        {
            if now == before {
                continue;
            }
            let groups = now.as_chunks_mut::<16>().0.iter_mut();
            for (index, (now, before)) in groups.zip(before.as_chunks::<16>().0).enumerate() {
                if now != before {
                    let offset = at * NEAR + index * 16;
                    let bytes = std::mem::replace(now, *before);
                    chunks.push(Chunk { offset, bytes });
                }
            }
        }
        chunks
    }
}

/// Where the instructions lie that are run.
pub struct Program {
    pub words: &'static mut [u32],
}

impl Program {
    pub const LEN: usize = 1 << 18;
    const START: u64 = 0x6_0000_0000;

    pub fn new() -> Self {
        let bytes = map(Self::START, Self::LEN * 4);
        let words = unsafe { std::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast(), Self::LEN) };
        Self { words }
    }

    pub fn address(index: usize) -> u64 {
        Self::START + index as u64 * 4
    }

    pub fn index(address: u64) -> usize {
        (address - Self::START) as usize / 4
    }

    pub fn translator(&self) -> Translator {
        let range = Self::START..Self::address(Self::LEN);
        Translator::new(move |address| range.contains(&address)).expect("code has room")
    }
}

/// Whether two vectors only differ in which number that is none they hold.
pub fn differ_in_nan(one: u128, other: u128) -> bool {
    let halves = |value: u128| [value as u64, (value >> 64) as u64];
    halves(one)
        .into_iter()
        .zip(halves(other))
        .all(|(one, other)| {
            let singles = |value: u64| [value as u32, (value >> 32) as u32].map(f32::from_bits);
            one == other
                || f64::from_bits(one).is_nan() && f64::from_bits(other).is_nan()
                || singles(one)
                    .into_iter()
                    .zip(singles(other))
                    .all(|(one, other)| {
                        one.to_bits() == other.to_bits() || one.is_nan() && other.is_nan()
                    })
        })
}
