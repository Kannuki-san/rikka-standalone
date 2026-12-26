use std::fmt;

use crate::Key;

const MAGIC: &[u8] = b"regf";
const ROOT_AT: usize = 0x24;
pub(crate) const BINS_AT: usize = 0x1000;
const CELL_HEADER_LEN: usize = 4;

/// Why a hive could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("file is not a registry hive")]
    Signature,
    #[error("hive refers outside itself")]
    Bounds,
    #[error("hive has unexpected cell {0:?}")]
    Cell([u8; 2]),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A hive over the bytes of its file.
pub struct Hive<B> {
    bytes: B,
    root: u32,
}

impl<B> fmt::Debug for Hive<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Hive")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

pub(crate) fn field<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    bytes
        .get(at..)
        .and_then(|rest| rest.first_chunk())
        .copied()
        .ok_or(Error::Bounds)
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    field(bytes, at).map(u16::from_le_bytes)
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    field(bytes, at).map(u32::from_le_bytes)
}

impl<B: AsRef<[u8]>> Hive<B> {
    pub fn new(bytes: B) -> Result<Self> {
        let contents = bytes.as_ref();
        if !contents.starts_with(MAGIC) {
            return Err(Error::Signature);
        }
        let root = u32_at(contents, ROOT_AT)?;
        Ok(Self { bytes, root })
    }

    /// The key every other lies under.
    pub fn root(&self) -> Result<Key<'_>> {
        self.key(self.root)
    }

    /// The key at an offset [`Key::offset`] gave.
    pub fn key(&self, offset: u32) -> Result<Key<'_>> {
        Key::new(Cells(self.bytes.as_ref()), offset)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cells<'a>(&'a [u8]);

impl<'a> Cells<'a> {
    pub(crate) fn get(self, offset: u32) -> Result<&'a [u8]> {
        let at = BINS_AT + offset as usize;
        let len = i32::from_le_bytes(field(self.0, at)?).unsigned_abs() as usize;
        self.0
            .get(at + CELL_HEADER_LEN..at.checked_add(len).ok_or(Error::Bounds)?)
            .ok_or(Error::Bounds)
    }
}
