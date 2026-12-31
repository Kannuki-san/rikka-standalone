use crate::blob::Hash;
use crate::error::{Error, Result};
use crate::fields::Fields;
use rikka_encoding::from_utf16_bytes_lossy;

const HEAD_LEN: usize = 102;
const STREAM_HEAD_LEN: usize = 38;
const ALIGNMENT: usize = 8;
const DEEPEST: usize = 256;
const IS_DIRECTORY: u32 = 0x10;
const IS_REPARSE_POINT: u32 = 0x400;

/// All files of an image.
#[derive(Clone, Debug)]
pub struct Image {
    /// The self-relative `SECURITY_DESCRIPTOR`s files refer to.
    pub descriptors: Vec<Vec<u8>>,
    /// The folder drive C: stands for.
    pub root: File,
}

/// A file or folder.
#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    /// The name of 8.3 letters, if it has one of its own.
    pub short_name: Option<String>,
    /// `FILE_ATTRIBUTE_*`.
    pub attributes: u32,
    /// Its place among the descriptors of the image.
    pub security: Option<usize>,
    /// Times in units of 100 ns since 1601.
    pub created: u64,
    pub accessed: u64,
    pub written: u64,
    /// Files of the same number other than 0 are one file with several names.
    pub link_group: u64,
    /// None for folders, and for files without contents.
    pub contents: Option<Hash>,
    pub reparse: Option<ReparsePoint>,
    /// Streams besides the contents, by their names; those that are empty have
    /// none.
    pub streams: Vec<(String, Option<Hash>)>,
    pub children: Vec<Self>,
}

/// What a file is that leads elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReparsePoint {
    pub tag: u32,
    /// What follows the tag and the length in `REPARSE_DATA_BUFFER`.
    pub data: Option<Hash>,
}

impl File {
    pub fn is_directory(&self) -> bool {
        self.attributes & IS_DIRECTORY != 0
    }
}

fn some(hash: Hash) -> Option<Hash> {
    (hash != Hash::NONE).then_some(hash)
}

fn after(at: usize, len: usize) -> Result<usize> {
    len.checked_next_multiple_of(ALIGNMENT)
        .and_then(|len| at.checked_add(len))
        .ok_or(Error::Damaged("list of files"))
}

struct Parser<'a> {
    bytes: &'a [u8],
    left: usize,
}

impl<'a> Parser<'a> {
    fn part(&self, at: usize, len: usize) -> Result<&'a [u8]> {
        at.checked_add(len)
            .and_then(|end| self.bytes.get(at..end))
            .ok_or(Error::Damaged("list of files"))
    }

    fn take(&mut self, at: usize, len: usize) -> Result<&'a [u8]> {
        self.left = self
            .left
            .checked_sub(len)
            .ok_or(Error::Damaged("folders without end"))?;
        self.part(at, len)
    }

    fn entry(&mut self, at: usize, depth: usize) -> Result<Option<(File, usize)>> {
        let len = Fields(self.part(at, 8)?).u64(0) as usize;
        if len <= 8 {
            return Ok(None);
        }
        if depth == DEEPEST {
            return Err(Error::Damaged("folders without end"));
        }
        let fields = Fields(self.take(at, HEAD_LEN)?);
        let attributes = fields.u32(8);
        let is_reparse_point = attributes & IS_REPARSE_POINT != 0;
        let stream_count = fields.u16(96);
        let short_len = usize::from(fields.u16(98));
        let name_len = usize::from(fields.u16(100));
        let name_at = at + HEAD_LEN;
        let short_at = match name_len {
            0 => name_at,
            len => name_at + len + 2,
        };
        let name = from_utf16_bytes_lossy(self.take(name_at, name_len)?);
        let short_name = match short_len {
            0 => None,
            len => Some(from_utf16_bytes_lossy(self.take(short_at, len)?)),
        };
        let mut hash = some(Hash(*fields.array(64)));
        let mut streams = Vec::new();
        let mut next = after(at, len)?;
        for _ in 0..stream_count {
            let fields = Fields(self.take(next, STREAM_HEAD_LEN)?);
            let len = fields.u64(0) as usize;
            let own = some(Hash(*fields.array(16)));
            let name_len = usize::from(fields.u16(36));
            if name_len == 0 {
                hash = hash.or(own);
            } else {
                streams.push((
                    from_utf16_bytes_lossy(self.take(next + STREAM_HEAD_LEN, name_len)?),
                    own,
                ));
            }
            if len < STREAM_HEAD_LEN {
                return Err(Error::Damaged("list of streams"));
            }
            next = after(next, len)?;
        }
        let children_at = fields.u64(16) as usize;
        let children = if attributes & IS_DIRECTORY != 0 && !is_reparse_point && children_at != 0 {
            self.folder(children_at, depth + 1)?
        } else {
            Vec::new()
        };
        let file = File {
            name,
            short_name,
            attributes,
            security: usize::try_from(fields.u32(12) as i32).ok(),
            created: fields.u64(40),
            accessed: fields.u64(48),
            written: fields.u64(56),
            link_group: if is_reparse_point { 0 } else { fields.u64(88) },
            contents: hash.filter(|_| !is_reparse_point && attributes & IS_DIRECTORY == 0),
            reparse: is_reparse_point.then(|| ReparsePoint {
                tag: fields.u32(88),
                data: hash,
            }),
            streams,
            children,
        };
        Ok(Some((file, next)))
    }

    fn folder(&mut self, mut at: usize, depth: usize) -> Result<Vec<File>> {
        let mut files = Vec::new();
        while let Some((file, next)) = self.entry(at, depth)? {
            files.push(file);
            at = next;
        }
        Ok(files)
    }
}

impl Image {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        let mut parser = Parser {
            bytes,
            left: bytes.len(),
        };
        let head = Fields(parser.part(0, 8)?);
        let (total, count) = (head.u32(0) as usize, head.u32(4) as usize);
        let lens = parser.part(8, count.saturating_mul(8))?;
        let mut at = 8 + lens.len();
        let mut descriptors = Vec::with_capacity(count);
        for len in lens.as_chunks::<8>().0 {
            let len = u64::from_le_bytes(*len) as usize;
            descriptors.push(parser.part(at, len)?.to_vec());
            at += len;
        }
        let root_at = total.max(8).next_multiple_of(ALIGNMENT);
        let (root, _) = parser
            .entry(root_at, 0)?
            .ok_or(Error::Damaged("no root folder"))?;
        Ok(Self { descriptors, root })
    }
}
