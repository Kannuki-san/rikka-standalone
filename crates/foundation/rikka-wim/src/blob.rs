use std::fmt;

use rikka_fs::ReadAt;

use crate::error::{Error, Result};
use crate::fields::Fields;
use crate::header::{RESOURCE_LEN, Resource, kind};

pub(crate) const ENTRY_LEN: usize = 50;
const HASH_LEN: usize = 20;
const LARGEST_TABLE: u64 = 1 << 30;

/// The SHA-1 digest contents are known by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hash(pub [u8; HASH_LEN]);

impl Hash {
    pub(crate) const NONE: Self = Self([0; HASH_LEN]);
}

impl fmt::Display for Hash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) resource: Resource,
    pub(crate) references: u32,
    pub(crate) hash: Hash,
}

impl Entry {
    fn parse(bytes: &[u8; ENTRY_LEN]) -> Self {
        let fields = Fields(bytes);
        Self {
            resource: Resource::parse(fields.array(0)),
            references: fields.u32(26),
            hash: Hash(*fields.array(30)),
        }
    }

    pub(crate) fn encode(self, resource: Resource, part: u16) -> [u8; ENTRY_LEN] {
        let mut bytes = [0; ENTRY_LEN];
        bytes[..RESOURCE_LEN].copy_from_slice(&resource.encode());
        bytes[24..26].copy_from_slice(&part.to_le_bytes());
        bytes[26..30].copy_from_slice(&self.references.to_le_bytes());
        bytes[30..].copy_from_slice(&self.hash.0);
        bytes
    }

    pub(crate) fn is_metadata(&self) -> bool {
        self.resource.is(kind::METADATA)
    }
}

pub(crate) fn read_plain(
    source: &impl ReadAt,
    resource: Resource,
    largest: u64,
) -> Result<Vec<u8>> {
    if resource.is(kind::COMPRESSED) {
        return Err(Error::Unsupported("compressed table"));
    }
    if resource.stored > largest {
        return Err(Error::Damaged("table too large"));
    }
    let mut bytes = vec![0; resource.stored as usize];
    source
        .read_exact_at(&mut bytes, resource.offset)
        .map_err(Error::Read)?;
    Ok(bytes)
}

pub(crate) fn read_table(source: &impl ReadAt, table: Resource) -> Result<Vec<u8>> {
    read_plain(source, table, LARGEST_TABLE)
}

pub(crate) fn parse_entries(bytes: &[u8]) -> Result<Vec<Entry>> {
    let (entries, rest) = bytes.as_chunks::<ENTRY_LEN>();
    if !rest.is_empty() {
        return Err(Error::Damaged("length of the table of contents"));
    }
    let entries = entries.iter().map(Entry::parse);
    Ok(entries
        .filter(|entry| !entry.resource.is(kind::FREE))
        .collect())
}
