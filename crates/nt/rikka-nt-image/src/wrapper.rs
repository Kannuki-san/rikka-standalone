use crate::writer::{Bytes, ImageHeader, PAGE, SectionHeader};
use crate::{Machine, Protection, Subsystem};

/// A part of a program with rights of its own.
#[derive(Clone, Copy, Debug)]
pub struct WrappedSection {
    pub name: &'static str,
    /// Where it is from the beginning of the image on, in whole pages.
    pub address: u32,
    pub len: u32,
    pub protection: Protection,
}

/// Makes a program for ring 0 that another linker laid out an image of
/// Windows: with headers in front of it and tables behind it.
#[derive(Clone, Debug)]
pub struct WrapperBuilder {
    name: String,
    version: [u16; 4],
    base: u64,
    entry: u32,
    sections: Vec<WrappedSection>,
    exports: Vec<(String, u32)>,
}

/// What makes a program an image.
#[derive(Clone, Debug)]
pub struct Wrapper {
    /// The first page of the image.
    pub headers: Vec<u8>,
    /// The last section, which programs may only read.
    pub tables: Vec<u8>,
}

fn traits(protection: Protection) -> u32 {
    const CODE: u32 = 0x20;
    const DATA: u32 = 0x40;
    let kind = if protection.execute { CODE } else { DATA };
    let rights = [
        (protection.execute, 0x2000_0000),
        (protection.read, 0x4000_0000),
        (protection.write, 0x8000_0000),
    ];
    let given = rights.iter().filter(|(is_given, _)| *is_given);
    given.fold(kind, |all, (_, right)| all | right)
}

fn header_of(section: &WrappedSection) -> SectionHeader {
    let mut name = [0; 8];
    for (to, letter) in name.iter_mut().zip(section.name.bytes()) {
        *to = letter;
    }
    SectionHeader {
        name,
        address: section.address,
        len: section.len,
        file: [section.address, section.len.next_multiple_of(PAGE)],
        traits: traits(section.protection),
    }
}

impl WrapperBuilder {
    /// The length of the headers, behind which the program begins.
    pub const HEADERS_LEN: u32 = PAGE;

    /// An image that is at `base` and starts at `entry` in it.
    #[must_use]
    pub fn new(name: impl Into<String>, version: [u16; 4], base: u64, entry: u32) -> Self {
        Self {
            name: name.into(),
            version,
            base,
            entry,
            sections: Vec::new(),
            exports: Vec::new(),
        }
    }

    /// The parts of the program, from the lowest address on.
    #[must_use]
    pub fn sections(mut self, sections: impl IntoIterator<Item = WrappedSection>) -> Self {
        self.sections.extend(sections);
        self
    }

    /// What others find in it, by name and address from its beginning on.
    #[must_use]
    pub fn exports(mut self, exports: impl IntoIterator<Item = (String, u32)>) -> Self {
        self.exports.extend(exports);
        self
    }

    /// Writes headers and tables, of which the latter belong behind the last
    /// part.
    #[must_use]
    pub fn build(&self) -> Wrapper {
        const FIRST_ORDINAL: u16 = 1;
        const EXECUTABLE_AND_LARGE: u16 = 0x0022;
        const NO_EXECUTE: u16 = 0x0100;
        let end = self.sections.last();
        let tables_at = end.map_or(PAGE, |last| {
            (last.address + last.len).next_multiple_of(PAGE)
        });
        let mut tables = Bytes::starting_at(tables_at);
        let functions: Vec<_> = self.exports.iter().map(|(_, address)| *address).collect();
        let names = self.exports.iter().zip(0..);
        let names = names.map(|((name, _), index)| (name.as_str(), index));
        let exports = tables.exports(&self.name, FIRST_ORDINAL, &functions, names.collect());
        let version = tables.version(&self.name, self.version);
        let tables_len = tables.bytes.len() as u32;
        let own = WrappedSection {
            name: ".edata",
            address: tables_at,
            len: tables_len,
            protection: Protection {
                read: true,
                ..Protection::default()
            },
        };
        let sections: Vec<_> = self.sections.iter().chain([&own]).map(header_of).collect();
        let code = self.sections.iter().find(|part| part.protection.execute);
        let headers = ImageHeader {
            machine: Machine::X64,
            kind: EXECUTABLE_AND_LARGE,
            subsystem: Subsystem::Native.code(),
            traits: NO_EXECUTE,
            base: self.base,
            entry: self.entry,
            code: code.map_or([0; 2], |part| [part.address, part.len]),
            file_unit: PAGE,
            image_len: tables_at + tables_len.next_multiple_of(PAGE),
            headers_len: Self::HEADERS_LEN,
            stack_and_heap: [0; 4],
            directories: [exports, [0; 2], version],
            sections: &sections,
        };
        tables.align_to(PAGE as usize);
        Wrapper {
            headers: headers.write(),
            tables: tables.bytes,
        }
    }
}
