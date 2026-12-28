use rikka_file_format::{BinaryFormat, Codec, DecodeError, Reader, Writer};
use rustc_hash::FxHashMap;

use crate::ShaderKey;

pub(crate) const FORMAT: BinaryFormat = BinaryFormat::new("shader index", *b"RKSHADER");
pub(crate) const RECORD_LEN: usize = ShaderKey::LEN + size_of::<u64>() + 2 * size_of::<u32>();

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) at: u64,
    pub(crate) stored_len: u32,
    pub(crate) len: u32,
}

impl Entry {
    pub(crate) fn end(&self) -> u64 {
        self.at + u64::from(self.stored_len)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Record {
    pub(crate) key: ShaderKey,
    pub(crate) entry: Entry,
}

impl Codec for Record {
    type Error = DecodeError;

    fn encode(&self, out: &mut Writer<'_>) {
        out.raw(&self.key.0);
        out.put(&self.entry.at);
        out.put(&self.entry.stored_len);
        out.put(&self.entry.len);
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            key: ShaderKey(input.array()?),
            entry: Entry {
                at: input.get()?,
                stored_len: input.get()?,
                len: input.get()?,
            },
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Index {
    pub(crate) entries: FxHashMap<ShaderKey, Entry>,
    pub(crate) end: u64,
}

impl Index {
    pub(crate) fn read(bytes: &[u8], stored: u64) -> Result<Self, DecodeError> {
        let mut input = Reader::new(bytes);
        FORMAT.read_header(&mut input)?;
        let (records, _) = input.rest().as_chunks::<RECORD_LEN>();
        let mut index = Self::default();
        for record in records {
            let Record { key, entry } = Reader::new(record).get()?;
            if entry
                .at
                .checked_add(entry.stored_len.into())
                .is_none_or(|end| end > stored)
            {
                continue;
            }
            index.insert(key, entry);
        }
        Ok(index)
    }

    pub(crate) fn insert(&mut self, key: ShaderKey, entry: Entry) {
        self.end = self.end.max(entry.end());
        self.entries.insert(key, entry);
    }
}
