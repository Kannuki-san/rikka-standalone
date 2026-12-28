use std::ops::Range;

use rikka_nt_ring0_abi::{EXPORT_LEN, EXPORTS_SECTION, PAGE_LEN};

use crate::{Error, Result};

const HEADER_LEN: usize = 64;
const PROGRAM_HEADER_LEN: usize = 56;
const LOADED: u32 = 1;
const DYNAMIC: u32 = 2;
const EXECUTABLE: u32 = 1;
const WRITABLE: u32 = 2;
const MOST_LEN: u64 = 64 << 20;

const RELOCATIONS: u64 = 7;
const RELOCATIONS_LEN: u64 = 8;
const PACKED_LEN: u64 = 35;
const PACKED: u64 = 36;
const RELOCATION_LEN: usize = 24;
const RELATIVE: u64 = 8;

/// A part of the kernel with rights of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Whole pages, counted in bytes from the beginning of the image.
    pub range: Range<u64>,
    pub writes: bool,
    pub executes: bool,
}

pub(crate) struct Program {
    pub(crate) bytes: Vec<u8>,
    pub(crate) segments: Vec<Segment>,
    pub(crate) entry: u64,
    pub(crate) exports: Vec<(String, u64)>,
}

fn word(bytes: &[u8], at: u64) -> Result<u64> {
    let at = usize::try_from(at).map_err(|_| Error::Kernel("address"))?;
    let found = bytes.get(at..).and_then(<[u8]>::first_chunk);
    found
        .map(|bytes| u64::from_le_bytes(*bytes))
        .ok_or(Error::Kernel("cut off"))
}

fn half(bytes: &[u8], at: usize) -> Result<u32> {
    let found = bytes.get(at..).and_then(<[u8]>::first_chunk);
    found
        .map(|bytes| u32::from_le_bytes(*bytes))
        .ok_or(Error::Kernel("cut off"))
}

struct Loader {
    base: u64,
    bytes: Vec<u8>,
}

impl Loader {
    fn shift(&mut self, at: u64) -> Result<()> {
        let value = word(&self.bytes, at)?;
        self.put(at, value.wrapping_add(self.base))
    }

    fn put(&mut self, at: u64, value: u64) -> Result<()> {
        let at = at as usize;
        let to = self.bytes.get_mut(at..).and_then(<[u8]>::first_chunk_mut);
        *to.ok_or(Error::Kernel("relocation outside"))? = value.to_le_bytes();
        Ok(())
    }

    fn relocate(&mut self, table: u64, len: u64) -> Result<()> {
        for at in (table..table.saturating_add(len)).step_by(RELOCATION_LEN) {
            let (to, kind) = (word(&self.bytes, at)?, word(&self.bytes, at + 8)?);
            if kind != RELATIVE {
                return Err(Error::Kernel("relocation of another kind"));
            }
            let value = word(&self.bytes, at + 16)?;
            self.put(to, value.wrapping_add(self.base))?;
        }
        Ok(())
    }

    fn relocate_packed(&mut self, table: u64, len: u64) -> Result<()> {
        const WORDS_IN_MAP: u64 = 63;
        let mut next = 0;
        for at in (table..table.saturating_add(len)).step_by(8) {
            let entry = word(&self.bytes, at)?;
            if entry & 1 == 0 {
                self.shift(entry)?;
                next = entry + 8;
                continue;
            }
            for bit in 0..WORDS_IN_MAP {
                if entry >> (bit + 1) & 1 != 0 {
                    self.shift(next + bit * 8)?;
                }
            }
            next += WORDS_IN_MAP * 8;
        }
        Ok(())
    }
}

fn exports_range(file: &[u8]) -> Result<Range<u64>> {
    const HEADERS_AT: u64 = 40;
    const COUNT_AND_NAMES_AT: usize = 60;
    const SECTION_HEADER_LEN: u64 = 64;
    const MISSING: Error = Error::Kernel("no exports");
    let headers_at = word(file, HEADERS_AT)?;
    let counted = half(file, COUNT_AND_NAMES_AT)?;
    let (count, names) = (counted & 0xffff, counted >> 16);
    let field = |section: u32, at: u64| {
        let header = headers_at.checked_add(u64::from(section) * SECTION_HEADER_LEN);
        word(file, header.ok_or(MISSING)?.saturating_add(at))
    };
    let names_at = field(names, 24)?;
    for section in 0..count {
        let name_at = names_at.saturating_add(field(section, 0)? & 0xffff_ffff);
        let name = file.get(name_at as usize..).unwrap_or_default();
        let is_it = name
            .strip_prefix(EXPORTS_SECTION.as_bytes())
            .is_some_and(|rest| rest.starts_with(&[0]));
        if is_it {
            let (address, len) = (field(section, 16)?, field(section, 32)?);
            return Ok(address..address.saturating_add(len));
        }
    }
    Err(MISSING)
}

impl Loader {
    fn exports(&self, range: Range<u64>) -> Result<Vec<(String, u64)>> {
        const OUTSIDE: Error = Error::Kernel("export outside");
        let len = self.bytes.len() as u64;
        let inside = |address: u64| {
            let at = address.wrapping_sub(self.base);
            (at < len).then_some(at).ok_or(OUTSIDE)
        };
        let export = |at: u64| {
            let name_at = inside(word(&self.bytes, at)?)? as usize;
            let name_len = word(&self.bytes, at + 8)? as usize;
            let name = self.bytes[name_at..].get(..name_len).ok_or(OUTSIDE)?;
            let address = inside(word(&self.bytes, at + 16)?)?;
            Ok((String::from_utf8_lossy(name).into_owned(), address))
        };
        range.step_by(EXPORT_LEN).map(export).collect()
    }
}

impl Program {
    pub(crate) fn shifted_by(self, distance: u64) -> Self {
        let mut bytes = vec![0; distance as usize];
        bytes.extend(self.bytes);
        let segments = self.segments.into_iter().map(|segment| Segment {
            range: segment.range.start + distance..segment.range.end + distance,
            ..segment
        });
        let exports = self.exports.into_iter();
        Self {
            bytes,
            segments: segments.collect(),
            entry: self.entry + distance,
            exports: exports.map(|(name, at)| (name, at + distance)).collect(),
        }
    }

    pub(crate) fn lay_out(file: &[u8], base: u64) -> Result<Self> {
        const MAGIC: &[u8] = b"\x7fELF\x02\x01";
        const MOVABLE: u32 = 3;
        const X86_64: u32 = 62;
        if file.len() < HEADER_LEN || !file.starts_with(MAGIC) {
            return Err(Error::Kernel("no program"));
        }
        if half(file, 16)? != MOVABLE | X86_64 << 16 {
            return Err(Error::Kernel("program of another kind"));
        }
        let entry = word(file, 24)?;
        let headers_at = word(file, 32)? as usize;
        let count = (half(file, 56)? & 0xffff) as usize;
        let mut loader = Loader {
            base,
            bytes: Vec::new(),
        };
        let mut segments = Vec::new();
        let mut dynamic = None;
        for index in 0..count {
            let at = headers_at
                .checked_add(index * PROGRAM_HEADER_LEN)
                .ok_or(Error::Kernel("address"))?;
            let (kind, flags) = (half(file, at)?, half(file, at + 4)?);
            let field = |number: usize| word(file, (at + number * 8) as u64);
            let (from, address, stored, len) = (field(1)?, field(2)?, field(4)?, field(5)?);
            match kind {
                LOADED => {
                    let end = address
                        .checked_add(len)
                        .filter(|&end| end <= MOST_LEN && stored <= len)
                        .ok_or(Error::Kernel("part too long"))?;
                    let range = address / PAGE_LEN * PAGE_LEN..end.next_multiple_of(PAGE_LEN);
                    let reaches = loader.bytes.len().max(range.end as usize);
                    loader.bytes.resize(reaches, 0);
                    let part = from
                        .checked_add(stored)
                        .and_then(|end| file.get(from as usize..end as usize))
                        .ok_or(Error::Kernel("cut off"))?;
                    loader.bytes[address as usize..][..part.len()].copy_from_slice(part);
                    segments.push(Segment {
                        range,
                        writes: flags & WRITABLE != 0,
                        executes: flags & EXECUTABLE != 0,
                    });
                }
                DYNAMIC => dynamic = Some(address..address.saturating_add(len)),
                _ => {}
            }
        }
        if let Some(range) = dynamic {
            let mut values = [0; PACKED as usize + 1];
            for at in range.step_by(16) {
                let (tag, value) = (word(&loader.bytes, at)?, word(&loader.bytes, at + 8)?);
                if tag == 0 {
                    break;
                }
                if let Some(to) = values.get_mut(tag as usize) {
                    *to = value;
                }
            }
            let of = |tag: u64| values[tag as usize];
            loader.relocate(of(RELOCATIONS), of(RELOCATIONS_LEN))?;
            loader.relocate_packed(of(PACKED), of(PACKED_LEN))?;
        }
        let is_code = |segment: &Segment| segment.executes && segment.range.contains(&entry);
        if !segments.iter().any(is_code) {
            return Err(Error::Kernel("no entry"));
        }
        Ok(Self {
            exports: loader.exports(exports_range(file)?)?,
            bytes: loader.bytes,
            segments,
            entry,
        })
    }
}
