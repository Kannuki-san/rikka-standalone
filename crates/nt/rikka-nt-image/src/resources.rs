use crate::Headers;
use crate::headers::Directory;

const HEADER_LEN: usize = 16;
const ENTRY_LEN: usize = 8;
const IS_DIRECTORY: u32 = 1 << 31;
const HAS_NAME: u32 = 1 << 31;

/// The resources of an image that is laid out as it appears in memory.
#[derive(Clone, Copy, Debug)]
pub struct Resources<'a> {
    bytes: &'a [u8],
    start: usize,
}

impl<'a> Resources<'a> {
    /// Finds the resources of the image `bytes` lay out, if it has any.
    pub fn of(bytes: &'a [u8], headers: &Headers) -> Option<Self> {
        let (start, _) = headers.directory(Directory::Resource)?;
        Some(Self {
            bytes,
            start: start as usize,
        })
    }

    /// The contents of a resource by the numbers of its kind and name; the
    /// first one of the kind without a name.
    pub fn find(&self, kind: u16, name: Option<u16>) -> Option<&'a [u8]> {
        let names = self.entry(0, Some(kind))?;
        let languages = self.entry(names, name)?;
        let data = self.start + self.entry(languages, None)?;
        let address = self.half(data)? as usize;
        let len = self.half(data + 4)? as usize;
        self.bytes.get(address..address.checked_add(len)?)
    }

    /// The text of a number, of which 16 follow each other in a resource.
    pub fn text(&self, number: u16) -> Option<String> {
        const TEXTS: u16 = 6;
        const PER_RESOURCE: u16 = 16;
        let mut rest = self.find(TEXTS, Some(number / PER_RESOURCE + 1))?;
        let mut text = &[][..];
        for _ in 0..=number % PER_RESOURCE {
            let (len, after) = rest.split_first_chunk()?;
            (text, rest) = after.split_at_checked(usize::from(u16::from_le_bytes(*len)) * 2)?;
        }
        let units = text.as_chunks().0.iter().copied().map(u16::from_le_bytes);
        char::decode_utf16(units).collect::<Result<_, _>>().ok()
    }

    fn half(&self, at: usize) -> Option<u32> {
        let bytes = self.bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    fn entry(&self, directory: usize, wanted: Option<u16>) -> Option<usize> {
        let at = self.start.checked_add(directory)?;
        let counts = self.half(at.checked_add(12)?)?;
        let count = (counts & 0xffff) + (counts >> 16);
        (0..count as usize)
            .map(|index| at + HEADER_LEN + index * ENTRY_LEN)
            .find_map(|entry| {
                let identifier = self.half(entry)?;
                let is_wanted = wanted.is_none_or(|wanted| {
                    identifier & HAS_NAME == 0 && identifier == u32::from(wanted)
                });
                let target = self.half(entry + 4)? & !IS_DIRECTORY;
                is_wanted.then_some(target as usize)
            })
    }
}
