use crate::Headers;
use crate::headers::Directory;
use crate::templates::counted_texts;

pub(crate) const MENU: u16 = 4;
pub(crate) const DIALOG: u16 = 5;
pub(crate) const TEXTS: u16 = 6;
pub(crate) const VERSION: u16 = 16;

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
        self.contents(self.entry(languages, None)?)
    }

    /// The resources of a kind that are there in a single language, each with
    /// the number of that.
    pub(crate) fn in_one_language(self, kind: u16) -> impl Iterator<Item = (u16, &'a [u8])> {
        let names = self.entry(0, Some(kind)).into_iter();
        names
            .flat_map(move |names| self.entries(names))
            .filter_map(move |(_, languages)| {
                let mut languages = self.entries(languages);
                let (language, data) = languages.next()?;
                let is_only = languages.next().is_none();
                is_only.then_some((language?, self.contents(data)?))
            })
    }

    /// The text of a number, of which 16 follow each other in a resource.
    pub fn text(&self, number: u16) -> Option<String> {
        const PER_RESOURCE: u16 = 16;
        let texts = self.find(TEXTS, Some(number / PER_RESOURCE + 1))?;
        let text = counted_texts(texts).nth((number % PER_RESOURCE).into())?;
        let units = text.as_chunks().0.iter().copied().map(u16::from_le_bytes);
        char::decode_utf16(units).collect::<Result<_, _>>().ok()
    }

    fn half(&self, at: usize) -> Option<u32> {
        let bytes = self.bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    }

    fn contents(&self, data: usize) -> Option<&'a [u8]> {
        let data = self.start + data;
        let address = self.half(data)? as usize;
        let len = self.half(data + 4)? as usize;
        self.bytes.get(address..address.checked_add(len)?)
    }

    fn entries(self, directory: usize) -> impl Iterator<Item = (Option<u16>, usize)> {
        let at = self.start + directory;
        let counts = self.half(at + 12).unwrap_or(0);
        let count = (counts & 0xffff) + (counts >> 16);
        (0..count as usize)
            .map(move |index| at + HEADER_LEN + index * ENTRY_LEN)
            .map_while(move |entry| {
                let identifier = self.half(entry)?;
                let number = (identifier & HAS_NAME == 0).then_some(identifier);
                let number = number.and_then(|number| number.try_into().ok());
                let target = self.half(entry + 4)? & !IS_DIRECTORY;
                Some((number, target as usize))
            })
    }

    fn entry(&self, directory: usize, wanted: Option<u16>) -> Option<usize> {
        self.entries(directory)
            .find(|(number, _)| wanted.is_none() || *number == wanted)
            .map(|(_, target)| target)
    }
}
