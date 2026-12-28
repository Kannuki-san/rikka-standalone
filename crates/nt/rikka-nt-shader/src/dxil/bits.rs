use std::collections::HashMap;

use crate::{Error, Result};

#[derive(Clone, Debug)]
pub(super) enum Entry {
    Block(Block),
    Record(Record),
}

#[derive(Clone, Debug)]
pub(super) struct Block {
    pub(super) id: u32,
    pub(super) entries: Vec<Entry>,
}

#[derive(Clone, Debug)]
pub(super) struct Record {
    pub(super) code: u32,
    pub(super) values: Vec<u64>,
}

impl Block {
    pub(super) fn blocks(&self, id: u32) -> impl Iterator<Item = &Self> {
        self.entries.iter().filter_map(move |entry| match entry {
            Entry::Block(block) if block.id == id => Some(block),
            _ => None,
        })
    }

    pub(super) fn records(&self) -> impl Iterator<Item = &Record> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Record(record) => Some(record),
            Entry::Block(_) => None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum Encoding {
    Literal(u64),
    Fixed(u32),
    Variable(u32),
    Array,
    Letter,
    Blob,
}

type Abbreviation = Vec<Encoding>;

const BLOCK_INFORMATION: u32 = 0;
const FIRST_WIDTH: u32 = 2;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    known: HashMap<u32, Vec<Abbreviation>>,
}

pub(super) fn read(bytes: &[u8]) -> Result<Vec<Block>> {
    const MAGIC: u64 = 0xdec0_4342;
    const WORD_BITS: usize = 32;
    let mut reader = Reader {
        bytes,
        at: 0,
        known: HashMap::new(),
    };
    if reader.fixed(32)? != MAGIC {
        return Err(Error::Damaged("bit stream"));
    }
    let mut blocks = Vec::new();
    while reader.at + WORD_BITS <= bytes.len() * 8 {
        if reader.fixed(FIRST_WIDTH)? != kind::ENTER {
            break;
        }
        blocks.push(reader.block()?);
    }
    Ok(blocks)
}

mod kind {
    pub(super) const END: u64 = 0;
    pub(super) const ENTER: u64 = 1;
    pub(super) const DEFINE: u64 = 2;
    pub(super) const PLAIN: u64 = 3;
    pub(super) const FIRST_ABBREVIATION: u64 = 4;
}

impl Reader<'_> {
    fn fixed(&mut self, width: u32) -> Result<u64> {
        let mut value = 0;
        let mut have = 0;
        while have < width {
            let byte = *self.bytes.get(self.at / 8).ok_or(Error::Truncated)?;
            let skip = (self.at % 8) as u32;
            let take = (8 - skip).min(width - have);
            let part = u64::from(byte >> skip) & ((1 << take) - 1);
            value |= part << have;
            have += take;
            self.at += take as usize;
        }
        Ok(value)
    }

    fn variable(&mut self, width: u32) -> Result<u64> {
        let more = 1 << (width - 1);
        let mut value = 0;
        let mut shift = 0;
        loop {
            let part = self.fixed(width)?;
            value |= (part & (more - 1)).checked_shl(shift).unwrap_or_default();
            if part & more == 0 {
                return Ok(value);
            }
            shift += width - 1;
        }
    }

    fn align(&mut self) {
        self.at = self.at.next_multiple_of(32);
    }

    fn block(&mut self) -> Result<Block> {
        let id = self.variable(8)? as u32;
        let width = self.variable(4)? as u32;
        self.align();
        let _len = self.fixed(32)?;
        let mut abbreviations = self.known.get(&id).cloned().unwrap_or_default();
        let mut entries = Vec::new();
        let mut described = None;
        loop {
            match self.fixed(width)? {
                kind::END => {
                    self.align();
                    return Ok(Block { id, entries });
                }
                kind::ENTER => entries.push(Entry::Block(self.block()?)),
                kind::DEFINE => {
                    let abbreviation = self.abbreviation()?;
                    match described {
                        Some(described) if id == BLOCK_INFORMATION => {
                            self.known.entry(described).or_default().push(abbreviation);
                        }
                        _ => abbreviations.push(abbreviation),
                    }
                }
                kind::PLAIN => {
                    let code = self.variable(6)? as u32;
                    let count = self.variable(6)?;
                    let values = (0..count)
                        .map(|_| self.variable(6))
                        .collect::<Result<Vec<_>>>()?;
                    if id == BLOCK_INFORMATION && code == 1 {
                        described = values.first().map(|id| *id as u32);
                    }
                    entries.push(Entry::Record(Record { code, values }));
                }
                number => {
                    let index = (number - kind::FIRST_ABBREVIATION) as usize;
                    let abbreviation = abbreviations
                        .get(index)
                        .cloned()
                        .ok_or(Error::Damaged("abbreviation"))?;
                    entries.push(Entry::Record(self.abbreviated(&abbreviation)?));
                }
            }
        }
    }

    fn abbreviation(&mut self) -> Result<Abbreviation> {
        let count = self.variable(5)?;
        (0..count)
            .map(|_| {
                if self.fixed(1)? == 1 {
                    return Ok(Encoding::Literal(self.variable(8)?));
                }
                Ok(match self.fixed(3)? {
                    1 => match self.variable(5)? as u32 {
                        0 => Encoding::Literal(0),
                        width => Encoding::Fixed(width),
                    },
                    2 => match self.variable(5)? as u32 {
                        0 => Encoding::Literal(0),
                        width => Encoding::Variable(width),
                    },
                    3 => Encoding::Array,
                    4 => Encoding::Letter,
                    5 => Encoding::Blob,
                    _ => return Err(Error::Damaged("encoding")),
                })
            })
            .collect()
    }

    fn single(&mut self, encoding: Encoding) -> Result<u64> {
        const LETTERS: &[u8; 64] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._";
        match encoding {
            Encoding::Literal(value) => Ok(value),
            Encoding::Fixed(width) => self.fixed(width),
            Encoding::Variable(width) => self.variable(width),
            Encoding::Letter => Ok(LETTERS[self.fixed(6)? as usize].into()),
            Encoding::Array | Encoding::Blob => Err(Error::Damaged("encoding")),
        }
    }

    fn abbreviated(&mut self, abbreviation: &[Encoding]) -> Result<Record> {
        let mut values = Vec::new();
        let mut encodings = abbreviation.iter();
        while let Some(encoding) = encodings.next() {
            match encoding {
                Encoding::Array => {
                    let element = *encodings.next().ok_or(Error::Damaged("array"))?;
                    let count = self.variable(6)?;
                    for _ in 0..count {
                        values.push(self.single(element)?);
                    }
                }
                Encoding::Blob => {
                    let count = self.variable(6)?;
                    self.align();
                    for _ in 0..count {
                        values.push(self.fixed(8)?);
                    }
                    self.align();
                }
                encoding => values.push(self.single(*encoding)?),
            }
        }
        if values.is_empty() {
            return Err(Error::Damaged("record"));
        }
        let code = values.remove(0) as u32;
        Ok(Record { code, values })
    }
}
