use std::ops::Range;

use crate::{Error, Result};

const HEADER_LEN: usize = 64;
pub(crate) const IDENTITY: [u8; 6] = [0x7f, b'E', b'L', b'F', 2, 1];
const SHARED: u16 = 3;
const PAGE: u64 = 4096;

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;

const TAG_NULL: u64 = 0;
const TAG_STRINGS: u64 = 5;
const TAG_SYMBOLS: u64 = 6;
const TAG_GNU_HASH: u64 = 0x6fff_fef5;

const SYMBOL_LEN: u64 = 24;

/// A processor an image is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    X86_64,
    Arm64,
}

impl Machine {
    /// The number headers have for it.
    pub(crate) const fn number(self) -> u16 {
        match self {
            Self::X86_64 => 62,
            Self::Arm64 => 183,
        }
    }
}

/// A part of an image that is mapped into memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub offset: u64,
    pub address: u64,
    pub file_len: u64,
    pub memory_len: u64,
    pub is_readable: bool,
    pub is_writable: bool,
    pub is_executable: bool,
}

impl Segment {
    /// The pages of the segment that come from the file.
    pub fn file_pages(&self) -> Range<u64> {
        let start = self.address & !(PAGE - 1);
        start..(self.address + self.file_len).next_multiple_of(PAGE)
    }

    /// The pages behind those of the file, which begin as zeros.
    pub fn zero_pages(&self) -> Range<u64> {
        let start = self.file_pages().end;
        start
            ..(self.address + self.memory_len)
                .next_multiple_of(PAGE)
                .max(start)
    }
}

/// A position-independent program or library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub entry: u64,
    pub headers_offset: u64,
    pub header_count: u16,
    pub segments: Vec<Segment>,
    dynamic: Option<u64>,
}

impl Image {
    /// Reads the headers of an image, which lie at the start of its file.
    pub fn parse(bytes: &[u8], wanted: Machine) -> Result<Self> {
        let header = bytes.get(..HEADER_LEN).ok_or(Error::Truncated)?;
        if header[..IDENTITY.len()] != IDENTITY || half(header, 16)? != SHARED {
            return Err(Error::Format);
        }
        let machine = half(header, 18)?;
        if machine != wanted.number() {
            return Err(Error::Machine(machine));
        }
        let headers_offset = long(header, 32)?;
        let header_len = usize::from(half(header, 54)?);
        let header_count = half(header, 56)?;
        let mut segments = Vec::new();
        let mut dynamic = None;
        for index in 0..usize::from(header_count) {
            let at = usize::try_from(headers_offset)
                .ok()
                .and_then(|at| at.checked_add(index * header_len))
                .ok_or(Error::Truncated)?;
            let part = bytes.get(at..).ok_or(Error::Truncated)?;
            let flags = word(part, 4)?;
            let segment = Segment {
                is_executable: flags & 1 != 0,
                is_writable: flags & 2 != 0,
                is_readable: flags & 4 != 0,
                offset: long(part, 8)?,
                address: long(part, 16)?,
                file_len: long(part, 32)?,
                memory_len: long(part, 40)?,
            };
            match word(part, 0)? {
                LOAD => segments.push(segment),
                DYNAMIC => dynamic = Some(segment.address),
                _ => {}
            }
        }
        let is_valid = segments.iter().all(|segment| {
            segment.offset % PAGE == segment.address % PAGE
                && segment.file_len <= segment.memory_len
                && segment.address.checked_add(segment.memory_len).is_some()
        });
        if segments.is_empty() || !is_valid {
            return Err(Error::Segments);
        }
        Ok(Self {
            entry: long(header, 24)?,
            headers_offset,
            header_count,
            segments,
            dynamic,
        })
    }

    /// How many bytes of addresses the image takes from its base on.
    pub fn len(&self) -> u64 {
        let ends = self.segments.iter().map(|segment| segment.zero_pages().end);
        ends.max().unwrap_or(0)
    }

    /// Whether the image has nothing to map.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where the headers of the segments lie from the base of the image on.
    pub fn headers_address(&self) -> Option<u64> {
        self.segments.iter().find_map(|segment| {
            let inside = self.headers_offset.checked_sub(segment.offset)?;
            (inside < segment.file_len).then_some(segment.address + inside)
        })
    }
}

/// The exported symbols of an image that a dynamic linker laid out in memory.
#[derive(Clone, Copy, Debug)]
pub struct Symbols {
    base: u64,
    strings: u64,
    symbols: u64,
    hash: u64,
}

impl Symbols {
    /// Finds the tables of an image that lies at `base`.
    ///
    /// # Safety
    ///
    /// The whole image has to stay mapped there while the symbols are used.
    pub unsafe fn in_memory(image: &Image, base: u64) -> Option<Self> {
        let mut entry = base + image.dynamic?;
        let (mut strings, mut symbols, mut hash) = (None, None, None);
        loop {
            let (tag, value) = unsafe { (read::<u64>(entry), read::<u64>(entry + 8)) };
            match tag {
                TAG_NULL => break,
                TAG_STRINGS => strings = Some(base + value),
                TAG_SYMBOLS => symbols = Some(base + value),
                TAG_GNU_HASH => hash = Some(base + value),
                _ => {}
            }
            entry += 16;
        }
        Some(Self {
            base,
            strings: strings?,
            symbols: symbols?,
            hash: hash?,
        })
    }

    /// The address of an exported symbol.
    pub fn find(&self, name: &str) -> Option<u64> {
        let wanted = gnu_hash(name);
        let [bucket_count, first, bloom_len, _] =
            [0, 4, 8, 12].map(|at| unsafe { read::<u32>(self.hash + at) });
        let buckets = self.hash + 16 + u64::from(bloom_len) * 8;
        let chains = buckets + u64::from(bucket_count) * 4;
        let bucket = buckets + u64::from(wanted.checked_rem(bucket_count)?) * 4;
        let mut index = unsafe { read::<u32>(bucket) };
        if index < first {
            return None;
        }
        loop {
            let hash = unsafe { read::<u32>(chains + u64::from(index - first) * 4) };
            if hash | 1 == wanted | 1 {
                let symbol = self.symbols + u64::from(index) * SYMBOL_LEN;
                let at = self.strings + u64::from(unsafe { read::<u32>(symbol) });
                let value = unsafe { read::<u64>(symbol + 8) };
                if value != 0 && unsafe { self.is_named(at, name) } {
                    return Some(self.base + value);
                }
            }
            if hash & 1 != 0 {
                return None;
            }
            index += 1;
        }
    }

    unsafe fn is_named(&self, at: u64, name: &str) -> bool {
        let expected = name.bytes().chain([0]);
        (at..)
            .zip(expected)
            .all(|(at, byte)| unsafe { read::<u8>(at) } == byte)
    }
}

unsafe fn read<T: Copy>(address: u64) -> T {
    unsafe { (address as *const T).read_unaligned() }
}

fn gnu_hash(name: &str) -> u32 {
    name.bytes().fold(5381, |hash: u32, byte| {
        hash.wrapping_mul(33).wrapping_add(byte.into())
    })
}

fn part<const LEN: usize>(bytes: &[u8], at: usize) -> Result<[u8; LEN]> {
    let part = bytes.get(at..).and_then(|rest| rest.first_chunk());
    part.copied().ok_or(Error::Truncated)
}

pub(crate) fn half(bytes: &[u8], at: usize) -> Result<u16> {
    part(bytes, at).map(u16::from_le_bytes)
}

pub(crate) fn word(bytes: &[u8], at: usize) -> Result<u32> {
    part(bytes, at).map(u32::from_le_bytes)
}

pub(crate) fn long(bytes: &[u8], at: usize) -> Result<u64> {
    part(bytes, at).map(u64::from_le_bytes)
}
