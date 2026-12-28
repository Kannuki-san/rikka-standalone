use crate::image::{IDENTITY, half, long, word};
use crate::{Error, Result};

const SECTIONS_AT: usize = 40;
const SECTION_LEN: usize = 64;
const SECTION_COUNT: usize = 60;
const DYNAMIC_SYMBOLS: u32 = 11;
const SYMBOL_LEN: usize = 24;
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

/// Lists what the file of a library for any 64-bit machine exports.
pub fn exports(file: &[u8]) -> Result<Vec<Export>> {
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
    let mut exports = Vec::new();
    for index in 0..usize::from(count) {
        let symbols = section(index)?;
        if word(symbols, 4)? != DYNAMIC_SYMBOLS {
            continue;
        }
        let names = content(section(word(symbols, 40)? as usize)?)?;
        for symbol in content(symbols)?.as_chunks::<SYMBOL_LEN>().0 {
            exports.extend(export(symbol, names)?);
        }
    }
    Ok(exports)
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
    let rest = names
        .get(word(symbol, 0)? as usize..)
        .ok_or(Error::Truncated)?;
    let name = rest
        .iter()
        .take(LONGEST_NAME)
        .take_while(|byte| **byte != 0);
    let name = String::from_utf8(name.copied().collect()).map_err(|_| Error::Format)?;
    Ok(Some(Export {
        name,
        kind,
        len: long(symbol, 16)?,
    }))
}
