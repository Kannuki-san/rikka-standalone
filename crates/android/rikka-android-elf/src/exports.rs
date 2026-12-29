use crate::image::{IDENTITY, half, long, word};
use crate::{Error, Result};

const SECTIONS_AT: usize = 40;
const SECTION_LEN: usize = 64;
const SECTION_COUNT: usize = 60;
const DYNAMIC: u32 = 6;
const DYNAMIC_SYMBOLS: u32 = 11;
const SYMBOL_LEN: usize = 24;
const ENTRY_LEN: usize = 16;
const NEEDED: u64 = 1;
const LONGEST_NAME: usize = 4096;

/// What an exported symbol stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Function,
    Object,
}

/// A symbol other libraries can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub kind: ExportKind,
    pub len: u64,
}

/// What a library is to others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    pub exports: Vec<Export>,
    /// The libraries it needs, whose symbols are found through it too.
    pub needs: Vec<String>,
}

/// Reads the interface of a library for any 64-bit machine from its file.
pub fn interface(file: &[u8]) -> Result<Interface> {
    if !file.starts_with(&IDENTITY) {
        return Err(Error::Format);
    }
    let sections = long(file, SECTIONS_AT)? as usize;
    let count = half(file, SECTION_COUNT)?;
    let section = |index: usize| {
        let at = sections.saturating_add(index * SECTION_LEN);
        file.get(at..).ok_or(Error::Truncated)
    };
    let content = |section: &[u8]| {
        let start = long(section, 24)? as usize;
        let end = start.saturating_add(long(section, 32)? as usize);
        file.get(start..end).ok_or(Error::Truncated)
    };
    let mut interface = Interface::default();
    for index in 0..usize::from(count) {
        let section_of_names = |of: &[u8]| content(section(word(of, 40)? as usize)?);
        let found = section(index)?;
        match word(found, 4)? {
            DYNAMIC_SYMBOLS => {
                let names = section_of_names(found)?;
                for symbol in content(found)?.as_chunks::<SYMBOL_LEN>().0 {
                    interface.exports.extend(export(symbol, names)?);
                }
            }
            DYNAMIC => {
                let names = section_of_names(found)?;
                for entry in content(found)?.as_chunks::<ENTRY_LEN>().0 {
                    if long(entry, 0)? == NEEDED {
                        interface.needs.push(name(names, long(entry, 8)? as usize)?);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(interface)
}

fn name(names: &[u8], at: usize) -> Result<String> {
    let rest = names.get(at..).ok_or(Error::Truncated)?.iter();
    let name = rest.take(LONGEST_NAME).take_while(|byte| **byte != 0);
    String::from_utf8(name.copied().collect()).map_err(|_| Error::Format)
}

fn export(symbol: &[u8], names: &[u8]) -> Result<Option<Export>> {
    const GLOBAL: u8 = 1;
    const WEAK: u8 = 2;
    const OBJECT: u8 = 1;
    const FUNCTION: u8 = 2;
    const INDIRECT_FUNCTION: u8 = 10;
    let info = symbol[4];
    let is_defined = half(symbol, 6)? != 0;
    if !is_defined || ![GLOBAL, WEAK].contains(&(info >> 4)) {
        return Ok(None);
    }
    let kind = match info & 15 {
        OBJECT => ExportKind::Object,
        FUNCTION | INDIRECT_FUNCTION => ExportKind::Function,
        _ => return Ok(None),
    };
    Ok(Some(Export {
        name: name(names, word(symbol, 0)? as usize)?,
        kind,
        len: long(symbol, 16)?,
    }))
}
