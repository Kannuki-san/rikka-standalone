/// Bytes with numbers in little-endian order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bytes<'a>(pub(crate) &'a [u8]);

impl<'a> Bytes<'a> {
    pub(crate) fn from(self, at: usize) -> Option<Self> {
        self.0.get(at..).map(Self)
    }

    pub(crate) fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }

    pub(crate) fn u16(self, at: usize) -> Option<u16> {
        let bytes = self.0.get(at..)?.first_chunk()?;
        Some(u16::from_le_bytes(*bytes))
    }

    pub(crate) fn u32(self, at: usize) -> Option<u32> {
        let bytes = self.0.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    }

    pub(crate) fn u64(self, at: usize) -> Option<u64> {
        let bytes = self.0.get(at..)?.first_chunk()?;
        Some(u64::from_le_bytes(*bytes))
    }

    /// The chunks that follow each other from here on: their kinds and bytes.
    pub(crate) fn chunks(self) -> impl Iterator<Item = (u16, Bytes<'a>)> {
        let mut rest = self;
        std::iter::from_fn(move || {
            let kind = rest.u16(0)?;
            let len = usize::try_from(rest.u32(4)?).ok()?;
            if len < CHUNK_HEADER_LEN {
                return None;
            }
            let chunk = Bytes(rest.0.get(..len)?);
            rest = rest.from(len)?;
            Some((kind, chunk))
        })
    }

    pub(crate) fn header_len(self) -> Option<usize> {
        self.u16(2).map(usize::from)
    }
}

const CHUNK_HEADER_LEN: usize = 8;

/// A value of an attribute or a resource.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nothing,
    Reference(u32),
    /// An attribute of the theme.
    Theme(u32),
    Text(String),
    Float(f32),
    Int(i32),
    Bool(bool),
    Color(u32),
    /// A size or a fraction, as Android packs them.
    Other {
        kind: u8,
        data: u32,
    },
}

impl Value {
    pub(crate) fn new(kind: u8, data: u32, text: impl FnOnce(u32) -> Option<String>) -> Self {
        match kind {
            0x00 => Self::Nothing,
            0x01 | 0x07 => Self::Reference(data),
            0x02 | 0x08 => Self::Theme(data),
            0x03 => text(data).map_or(Self::Nothing, Self::Text),
            0x04 => Self::Float(f32::from_bits(data)),
            0x10 | 0x11 => Self::Int(data as i32),
            0x12 => Self::Bool(data != 0),
            0x1c..=0x1f => Self::Color(data),
            kind => Self::Other { kind, data },
        }
    }
}
