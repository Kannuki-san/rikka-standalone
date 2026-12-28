use crate::read::{text_at, u16_at, u32_at};
use crate::{Directory, Headers, Result};

/// A named export and the relative address it stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Export<'a> {
    pub name: &'a [u8],
    pub address: u32,
}

/// The named exports of an image, sorted by name as the linker writes them.
#[derive(Clone, Copy, Debug)]
pub struct Exports<'a> {
    bytes: &'a [u8],
    directory: usize,
    count: usize,
    functions: usize,
    names: usize,
    ordinals: usize,
}

impl<'a> Exports<'a> {
    pub(crate) fn parse(bytes: &'a [u8], headers: &Headers) -> Result<Self> {
        let Some((address, _)) = headers.directory(Directory::Export) else {
            return Ok(Self {
                bytes,
                directory: 0,
                count: 0,
                functions: 0,
                names: 0,
                ordinals: 0,
            });
        };
        let at = address as usize;
        Ok(Self {
            bytes,
            directory: at,
            count: u32_at(bytes, at + 24)? as usize,
            functions: u32_at(bytes, at + 28)? as usize,
            names: u32_at(bytes, at + 32)? as usize,
            ordinals: u32_at(bytes, at + 36)? as usize,
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = Result<Export<'a>>> + use<'a> {
        let exports = *self;
        (0..exports.count).map(move |index| exports.at(index))
    }

    /// The relative address of the export called `name`.
    pub fn find(&self, name: &str) -> Result<Option<u32>> {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = low.midpoint(high);
            let export = self.at(middle)?;
            match export.name.cmp(name.as_bytes()) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Ok(Some(export.address)),
            }
        }
        Ok(None)
    }

    pub(crate) fn place_of(&self, name: &str) -> Result<Option<usize>> {
        for index in 0..self.count {
            if self.at(index)?.name == name.as_bytes() {
                let ordinal = usize::from(u16_at(self.bytes, self.ordinals + index * 2)?);
                return Ok(Some(self.functions + ordinal * 4));
            }
        }
        Ok(None)
    }

    pub(crate) fn addresses(&self) -> Result<Vec<u32>> {
        let count = u32_at(self.bytes, self.directory + 20)? as usize;
        (0..count)
            .map(|index| u32_at(self.bytes, self.functions + index * 4))
            .collect()
    }

    fn at(&self, index: usize) -> Result<Export<'a>> {
        let name = u32_at(self.bytes, self.names + index * 4)? as usize;
        let ordinal = usize::from(u16_at(self.bytes, self.ordinals + index * 2)?);
        Ok(Export {
            name: text_at(self.bytes, name)?,
            address: u32_at(self.bytes, self.functions + ordinal * 4)?,
        })
    }
}
