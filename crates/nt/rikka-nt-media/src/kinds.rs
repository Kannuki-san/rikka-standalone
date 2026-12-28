//! What streams of DirectShow say they are.

use rikka_nt_com::Guid;

use crate::keys::{AUDIO, VIDEO};

const PICTURE: Guid = Guid::new("05589f80-c356-11ce-bf01-00aa0055595a");
const PICTURE_2: Guid = Guid::new("f72a76a0-eb0a-11d0-ace4-0000c0cc16ba");
const MPEG1_PICTURE: Guid = Guid::new("05589f82-c356-11ce-bf01-00aa0055595a");
const MPEG2_PICTURE: Guid = Guid::new("e06d80e3-db46-11cf-b4d1-00805f6cbbea");
const WAVE: Guid = Guid::new("05589f81-c356-11ce-bf01-00aa0055595a");

/// `AM_MEDIA_TYPE`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    pub major: Guid,
    pub subtype: Guid,
    pub is_compressed: bool,
    /// How long samples are where all are alike, and zero otherwise.
    pub sample_len: u32,
    pub format: Guid,
    /// What `format` says it is.
    pub block: Vec<u8>,
}

/// What a block says of pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureBlock {
    /// How large they are in memory.
    pub room: (u32, u32),
    /// How large the part to look at is.
    pub visible: (u32, u32),
    /// How long each lasts, in units of 100 ns.
    pub duration: i64,
    /// What the container says before the first.
    pub header: Vec<u8>,
    /// How many bytes tell the length of a unit, if any do.
    pub prefix_len: u32,
}

/// What a block says of sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaveBlock {
    pub channels: u32,
    pub rate: u32,
    pub extra: Vec<u8>,
}

/// Uncompressed pictures, or those of H.264 from a container.
#[derive(Clone, Copy, Debug)]
pub struct Pictures<'a> {
    pub subtype: Guid,
    pub size: (u32, u32),
    pub duration: i64,
    /// How many bits a pixel takes, and all of a picture; zero where that
    /// differs.
    pub bits: u16,
    pub len: u32,
    /// Units after 16 bits of their lengths, and how many bytes the lengths
    /// take in the stream.
    pub coded: Option<(&'a [u8], u32)>,
}

const DURATION_AT: usize = 40;
const BITMAP_AT: usize = 48;
const BITMAP_2_AT: usize = 72;
const BITMAP_LEN: usize = 40;

fn number(block: &[u8], at: usize) -> Option<u32> {
    let bytes = block.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

fn short(block: &[u8], at: usize) -> Option<u16> {
    let bytes = block.get(at..)?.first_chunk()?;
    Some(u16::from_le_bytes(*bytes))
}

impl Kind {
    /// Whether another names the same format, or leaves it open.
    #[must_use]
    pub fn is_wanted_by(&self, other: &Self) -> bool {
        const OPEN: Guid = Guid([0; 16]);
        let fits = |own: Guid, wanted: Guid| wanted == OPEN || wanted == own;
        fits(self.major, other.major)
            && fits(self.subtype, other.subtype)
            && fits(self.format, other.format)
    }

    /// What it says of pictures, if it is of some.
    #[must_use]
    pub fn pictures(&self) -> Option<PictureBlock> {
        const HEADER_AT: usize = BITMAP_2_AT + BITMAP_LEN;
        let block = &self.block;
        let bitmap = match self.format {
            PICTURE | MPEG1_PICTURE => BITMAP_AT,
            PICTURE_2 | MPEG2_PICTURE => BITMAP_2_AT,
            _ => return None,
        };
        let edge = |at| number(block, at).map(u32::cast_signed);
        let room = (
            edge(bitmap + 4)?.unsigned_abs(),
            edge(bitmap + 8)?.unsigned_abs(),
        );
        let [left, top, right, bottom] = [edge(0)?, edge(4)?, edge(8)?, edge(12)?];
        let side = |from: i32, to: i32, room: u32| match to.saturating_sub(from) {
            1.. if to.unsigned_abs() <= room => (to - from) as u32,
            _ => room,
        };
        let (header, prefix_len) = match self.format {
            MPEG1_PICTURE => {
                const LEN_AT: usize = BITMAP_AT + BITMAP_LEN + 4;
                (rest(block, LEN_AT, LEN_AT + 4)?, 0)
            }
            MPEG2_PICTURE => (
                rest(block, HEADER_AT + 4, HEADER_AT + 20)?,
                number(block, HEADER_AT + 16)?,
            ),
            _ => (Vec::new(), 0),
        };
        let duration = block.get(DURATION_AT..)?.first_chunk()?;
        Some(PictureBlock {
            room,
            visible: (side(left, right, room.0), side(top, bottom, room.1)),
            duration: i64::from_le_bytes(*duration),
            header,
            prefix_len,
        })
    }

    /// What it says of sound, if it is of some.
    #[must_use]
    pub fn wave(&self) -> Option<WaveBlock> {
        const LEN_AT: usize = 16;
        const EXTRA_AT: usize = 18;
        if self.format != WAVE {
            return None;
        }
        let extra_len = short(&self.block, LEN_AT).unwrap_or(0).into();
        let extra = self.block.get(EXTRA_AT..).unwrap_or_default();
        Some(WaveBlock {
            channels: short(&self.block, 2)?.into(),
            rate: number(&self.block, 4)?,
            extra: extra[..extra.len().min(extra_len)].to_vec(),
        })
    }

    /// Describes pictures in each of the ways programs know, best first.
    #[must_use]
    pub fn of_pictures(pictures: &Pictures<'_>) -> Vec<Self> {
        let of = |format: Guid| Self {
            major: VIDEO,
            subtype: pictures.subtype,
            is_compressed: pictures.coded.is_some(),
            sample_len: pictures.len,
            format,
            block: pictures.block(format),
        };
        if pictures.coded.is_some() {
            vec![of(MPEG2_PICTURE)]
        } else {
            vec![of(PICTURE_2), of(PICTURE)]
        }
    }

    /// Describes sound whose samples take so many bits, or none where that
    /// differs.
    #[must_use]
    pub fn of_sound(tag: u16, channels: u32, rate: u32, bits: u16, extra: &[u8]) -> Self {
        let align = (channels as u16 * bits / 8).max(1);
        let mut block = Vec::new();
        block.extend(tag.to_le_bytes());
        block.extend((channels as u16).to_le_bytes());
        block.extend(rate.to_le_bytes());
        block.extend((rate * u32::from(align)).to_le_bytes());
        block.extend(align.to_le_bytes());
        block.extend(bits.to_le_bytes());
        block.extend((extra.len() as u16).to_le_bytes());
        block.extend(extra);
        Self {
            major: AUDIO,
            subtype: crate::keys::numbered(tag.into()),
            is_compressed: bits == 0,
            sample_len: if bits == 0 { 0 } else { align.into() },
            format: WAVE,
            block,
        }
    }
}

fn rest(block: &[u8], len_at: usize, at: usize) -> Option<Vec<u8>> {
    let len = number(block, len_at)? as usize;
    let rest = block.get(at..).unwrap_or_default();
    Some(rest[..rest.len().min(len)].to_vec())
}

impl Pictures<'_> {
    fn block(&self, format: Guid) -> Vec<u8> {
        const SECOND: i64 = 10_000_000;
        let mut block = Vec::new();
        let (width, height) = self.size;
        for _ in 0..2 {
            for edge in [0, 0, width, height] {
                block.extend(edge.to_le_bytes());
            }
        }
        let bits = i64::from(self.len) * 8 * SECOND / self.duration.max(1);
        block.extend((bits.min(i64::from(u32::MAX)) as u32).to_le_bytes());
        block.extend(0_u32.to_le_bytes());
        block.extend(self.duration.to_le_bytes());
        if format != PICTURE {
            for number in [0, 0, width, height, 0, 0] {
                block.extend(number.to_le_bytes());
            }
        }
        block.extend((BITMAP_LEN as u32).to_le_bytes());
        block.extend(width.to_le_bytes());
        block.extend(height.to_le_bytes());
        block.extend(1_u16.to_le_bytes());
        block.extend(self.bits.to_le_bytes());
        block.extend(&self.subtype.0[..4]);
        block.extend(self.len.to_le_bytes());
        block.extend([0; 16]);
        if let Some((header, prefix_len)) = self.coded {
            for number in [0, header.len() as u32, 0, 0, prefix_len] {
                block.extend(number.to_le_bytes());
            }
            block.extend(header);
        }
        block
    }
}
