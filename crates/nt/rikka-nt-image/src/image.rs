use crate::exports::Exports;
use crate::imports::{self, ImportedLibrary};
use crate::relocations;
use crate::stubs::{self, SystemCall};
use crate::{Directory, Error, Headers, Result};

const PAGE: u32 = 0x1000;

/// An image as it lies in its file.
#[derive(Debug)]
pub struct Image<'a> {
    bytes: &'a [u8],
    headers: Headers,
}

impl<'a> Image<'a> {
    /// Reads the headers of `bytes`, the whole contents of an image file.
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let headers = Headers::parse(bytes)?;
        Ok(Self { bytes, headers })
    }

    pub fn headers(&self) -> &Headers {
        &self.headers
    }

    /// Lays the image out as it appears in memory at its preferred base.
    ///
    /// Sections shorter in the file than in memory end in zeros, and file data
    /// beyond a section's size in memory is kept up to its last page, as
    /// Windows maps it.
    pub fn flatten(&self) -> Result<FlatImage> {
        let mut flat = vec![0; self.headers.mapped_size()];
        let headers_len = (self.headers.headers_size as usize).min(self.bytes.len());
        flat[..headers_len].copy_from_slice(&self.bytes[..headers_len]);
        for section in &self.headers.sections {
            let len = section.file_size.min(section.mapped_size()) as usize;
            if section.file_offset == 0 || len == 0 {
                continue;
            }
            let start = section.file_offset as usize;
            let available = self
                .bytes
                .len()
                .checked_sub(start)
                .ok_or(Error::Truncated)?;
            let len = len.min(available);
            let address = section.address as usize;
            flat.get_mut(address..address + len)
                .ok_or(Error::SectionBounds)?
                .copy_from_slice(&self.bytes[start..start + len]);
        }
        Ok(FlatImage {
            bytes: flat,
            headers: self.headers.clone(),
        })
    }
}

/// An image laid out as it appears in memory, addressed by relative address.
#[derive(Clone, Debug)]
pub struct FlatImage {
    bytes: Vec<u8>,
    headers: Headers,
}

impl FlatImage {
    /// Reads an image that is already laid out, as [`Image::flatten`] leaves it.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        let headers = Headers::parse(&bytes)?;
        if bytes.len() != headers.mapped_size() {
            return Err(Error::Truncated);
        }
        Ok(Self { bytes, headers })
    }

    pub fn headers(&self) -> &Headers {
        &self.headers
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn exports(&self) -> Result<Exports<'_>> {
        Exports::parse(&self.bytes, &self.headers)
    }

    /// The libraries the image needs to be loaded.
    pub fn imported_libraries(&self) -> Result<Vec<ImportedLibrary>> {
        imports::libraries(&self.bytes, &self.headers)
    }

    /// Moves the image to `base`, in its addresses and in its headers.
    pub fn relocate(&mut self, base: u64) -> Result<()> {
        relocations::relocate(&mut self.bytes, &mut self.headers, base)
    }

    /// The system call stubs among the exports, redirected or not, ordered by
    /// number.
    pub fn system_calls(&self) -> Result<Vec<SystemCall<'_>>> {
        stubs::find(&self.bytes, &self.exports()?)
    }

    /// The addresses and numbers of all system call stubs, exported or not.
    pub fn stubs(&self) -> Vec<(u32, u32)> {
        stubs::all(&self.bytes)
    }

    /// Replaces the bytes at `address`.
    pub fn patch(&mut self, address: u32, code: &[u8]) -> Result<()> {
        let start = address as usize;
        self.bytes
            .get_mut(start..start + code.len())
            .ok_or(Error::Truncated)?
            .copy_from_slice(code);
        Ok(())
    }

    /// Lets another library answer for the export called `name`: `to` names
    /// that library and its export with a dot between them.
    ///
    /// The text goes behind the section that holds the exports, up to which
    /// addresses then mean such texts; so no export may lie there.
    pub fn forward(&mut self, name: &str, to: &str) -> Result<()> {
        let (address, len) = self
            .headers
            .directory(Directory::Export)
            .ok_or(Error::Exports)?;
        let exports = self.exports()?;
        let place = exports.place_of(name)?.ok_or(Error::Exports)?;
        let mut sections = self.headers.sections.iter();
        let holder = sections
            .find(|section| (section.address..section.address + section.size).contains(&address))
            .ok_or(Error::Exports)?;
        let text = [to.as_bytes(), &[0]].concat();
        let at = (address + len).max(holder.address + holder.size);
        let end = at + text.len() as u32;
        let is_taken = |export: &u32| (address + len..end).contains(export);
        let has_room = end <= holder.address + holder.size.next_multiple_of(PAGE);
        if !has_room || exports.addresses()?.iter().any(is_taken) {
            return Err(Error::Exports);
        }
        self.patch(at, &text)?;
        self.patch(place as u32, &at.to_le_bytes())?;
        let entry = self.headers.directories_offset + Directory::Export as usize * 8;
        self.patch(entry as u32 + 4, &(end - address).to_le_bytes())?;
        self.headers
            .set_directory(Directory::Export, (address, end - address));
        Ok(())
    }
}
