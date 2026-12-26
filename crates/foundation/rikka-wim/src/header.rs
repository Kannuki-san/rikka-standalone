use rikka_fs::ReadAt;

use crate::error::{Error, Result};
use crate::fields::Fields;

const MAGIC: &[u8; 8] = b"MSWIM\0\0\0";
pub(crate) const HEADER_LEN: usize = 208;
pub(crate) const RESOURCE_LEN: usize = 24;

const AT_FLAGS: usize = 16;
const AT_CHUNK_SIZE: usize = 20;
const AT_PART: usize = 40;
const AT_PARTS: usize = 42;
const AT_IMAGES: usize = 44;
const AT_BLOBS: usize = 48;
const AT_XML: usize = 72;
const AT_BOOT_METADATA: usize = 96;
const AT_BOOT_IMAGE: usize = 120;
const AT_INTEGRITY: usize = 124;

const IS_COMPRESSED: u32 = 0x0000_0002;
const IS_SPANNED: u32 = 0x0000_0008;
const IS_BEING_WRITTEN: u32 = 0x0000_0040;
const IS_XPRESS: u32 = 0x0002_0000;
const IS_LZX: u32 = 0x0004_0000;
const IS_LZMS: u32 = 0x0008_0000;
const IS_XPRESS_2: u32 = 0x0020_0000;

pub(crate) mod kind {
    pub(crate) const FREE: u8 = 0x01;
    pub(crate) const METADATA: u8 = 0x02;
    pub(crate) const COMPRESSED: u8 = 0x04;
    pub(crate) const SOLID: u8 = 0x10;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compression {
    None,
    Xpress,
    Lzx,
    Lzms,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Resource {
    pub(crate) stored: u64,
    pub(crate) flags: u8,
    pub(crate) offset: u64,
    pub(crate) original: u64,
}

impl Resource {
    pub(crate) fn parse(bytes: &[u8; RESOURCE_LEN]) -> Self {
        let fields = Fields(bytes);
        Self {
            stored: fields.u64(0) & ((1 << 56) - 1),
            flags: bytes[7],
            offset: fields.u64(8),
            original: fields.u64(16),
        }
    }

    pub(crate) fn encode(self) -> [u8; RESOURCE_LEN] {
        let mut bytes = [0; RESOURCE_LEN];
        bytes[..8].copy_from_slice(&self.stored.to_le_bytes());
        bytes[7] = self.flags;
        bytes[8..16].copy_from_slice(&self.offset.to_le_bytes());
        bytes[16..].copy_from_slice(&self.original.to_le_bytes());
        bytes
    }

    pub(crate) fn uncompressed(flags: u8, offset: u64, len: u64) -> Self {
        Self {
            stored: len,
            flags: flags & !kind::COMPRESSED,
            offset,
            original: len,
        }
    }

    pub(crate) fn is(&self, kind: u8) -> bool {
        self.flags & kind != 0
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Header {
    pub(crate) raw: [u8; HEADER_LEN],
    pub(crate) compression: Compression,
    pub(crate) chunk_size: u32,
    pub(crate) images: u32,
    pub(crate) blobs: Resource,
    pub(crate) xml: Resource,
    pub(crate) boot_image: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Part {
    pub(crate) number: u16,
    pub(crate) total: u16,
    pub(crate) blobs: Resource,
    pub(crate) xml: Resource,
    pub(crate) boot_metadata: Resource,
}

impl Header {
    pub(crate) fn read(source: &impl ReadAt) -> Result<Self> {
        let mut raw = [0; HEADER_LEN];
        source.read_exact_at(&mut raw, 0).map_err(Error::Read)?;
        if raw[..MAGIC.len()] != *MAGIC {
            return Err(Error::Foreign);
        }
        let fields = Fields(&raw);
        if fields.u32(8) as usize != HEADER_LEN {
            return Err(Error::Unsupported("header of another version"));
        }
        if fields.u16(AT_PARTS) != 1 {
            return Err(Error::Unsupported("one part of several"));
        }
        let flags = fields.u32(AT_FLAGS);
        let compression = match flags {
            flags if flags & IS_COMPRESSED == 0 => Compression::None,
            flags if flags & (IS_XPRESS | IS_XPRESS_2) != 0 => Compression::Xpress,
            flags if flags & IS_LZX != 0 => Compression::Lzx,
            flags if flags & IS_LZMS != 0 => Compression::Lzms,
            _ => return Err(Error::Unsupported("unknown compression")),
        };
        Ok(Self {
            compression,
            chunk_size: fields.u32(AT_CHUNK_SIZE),
            images: fields.u32(AT_IMAGES),
            blobs: Resource::parse(fields.array(AT_BLOBS)),
            xml: Resource::parse(fields.array(AT_XML)),
            boot_image: fields.u32(AT_BOOT_IMAGE),
            raw,
        })
    }

    pub(crate) fn encode_part(&self, part: Part) -> [u8; HEADER_LEN] {
        let mut raw = self.raw;
        let flags = Fields(&raw).u32(AT_FLAGS);
        let flags = (flags | IS_SPANNED) & !IS_BEING_WRITTEN;
        let mut put = |at: usize, bytes: &[u8]| raw[at..at + bytes.len()].copy_from_slice(bytes);
        put(AT_FLAGS, &flags.to_le_bytes());
        put(AT_PART, &part.number.to_le_bytes());
        put(AT_PARTS, &part.total.to_le_bytes());
        put(AT_BLOBS, &part.blobs.encode());
        put(AT_XML, &part.xml.encode());
        put(AT_BOOT_METADATA, &part.boot_metadata.encode());
        put(AT_INTEGRITY, &Resource::default().encode());
        raw
    }
}
