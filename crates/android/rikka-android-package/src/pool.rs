use crate::read::Bytes;

const IS_UTF8: u32 = 1 << 8;

/// The texts of a document or a table, each stored once.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pool(Vec<String>);

impl Pool {
    pub(crate) fn read(chunk: Bytes<'_>) -> Option<Self> {
        let count = chunk.u32(8)? as usize;
        let is_utf8 = chunk.u32(16)? & IS_UTF8 != 0;
        let start = chunk.u32(20)? as usize;
        let offsets = chunk.from(chunk.header_len()?)?;
        if count > offsets.0.len() / 4 {
            return None;
        }
        let texts = chunk.from(start)?;
        let text = |index: usize| {
            let at = texts.from(offsets.u32(index * 4)? as usize)?;
            if is_utf8 { utf8(at) } else { utf16(at) }
        };
        Some(Self(
            (0..count)
                .map(|index| text(index).unwrap_or_default())
                .collect(),
        ))
    }

    pub(crate) fn get(&self, index: u32) -> Option<&str> {
        self.0.get(index as usize).map(String::as_str)
    }

    pub(crate) fn owned(&self, index: u32) -> Option<String> {
        self.get(index).map(str::to_owned)
    }
}

fn utf8(bytes: Bytes<'_>) -> Option<String> {
    let mut at = 0;
    let mut len = || {
        let first = usize::from(bytes.u8(at)?);
        at += 1;
        if first & 0x80 == 0 {
            return Some(first);
        }
        let second = usize::from(bytes.u8(at)?);
        at += 1;
        Some((first & 0x7f) << 8 | second)
    };
    let _units = len()?;
    let len = len()?;
    let text = bytes.0.get(at..at + len)?;
    Some(String::from_utf8_lossy(text).into_owned())
}

fn utf16(bytes: Bytes<'_>) -> Option<String> {
    let first = usize::from(bytes.u16(0)?);
    let (at, len) = match first & 0x8000 {
        0 => (2, first),
        _ => (4, (first & 0x7fff) << 16 | usize::from(bytes.u16(2)?)),
    };
    let text = bytes.0.get(at..at + len * 2)?;
    let units = text
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
    let text = char::decode_utf16(units).map(|part| part.unwrap_or(char::REPLACEMENT_CHARACTER));
    Some(text.collect())
}
