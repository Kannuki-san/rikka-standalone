use crate::read::{text_at, u32_at};
use crate::{Directory, Headers, Result};

const DESCRIPTOR_LEN: usize = 20;
const NAME_AT: usize = 12;
const PLACES_AT: usize = 16;

/// A library an image takes functions from. The addresses are relative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedLibrary {
    pub name: String,
    /// Where the image lists the functions it asks for.
    pub functions: u32,
    /// Where it wants their addresses, in the same order.
    pub places: u32,
}

pub(crate) fn libraries(bytes: &[u8], headers: &Headers) -> Result<Vec<ImportedLibrary>> {
    let Some((address, _)) = headers.directory(Directory::Import) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for at in (address as usize..).step_by(DESCRIPTOR_LEN) {
        let name = u32_at(bytes, at + NAME_AT)?;
        if name == 0 {
            break;
        }
        let (functions, places) = (u32_at(bytes, at)?, u32_at(bytes, at + PLACES_AT)?);
        found.push(ImportedLibrary {
            name: String::from_utf8_lossy(text_at(bytes, name as usize)?).into_owned(),
            functions: if functions == 0 { places } else { functions },
            places,
        });
    }
    Ok(found)
}
