use crate::Machine;
use crate::writer::{Bytes, ImageHeader, PAGE, Place, SectionHeader};

const FILE_UNIT: u32 = 0x200;

/// A function a library exports.
#[derive(Clone, Debug)]
pub struct LibraryExport {
    /// Its name, unless programs know it only by its number.
    pub name: Option<&'static str>,
    pub ordinal: u16,
    pub code: Vec<u8>,
}

/// A library to be written.
#[derive(Clone, Debug)]
pub struct LibraryBuilder {
    machine: Machine,
    name: String,
    entry: Vec<u8>,
    exports: Vec<LibraryExport>,
    imports: Vec<(&'static str, Vec<&'static str>)>,
    version: Option<[u16; 4]>,
}

/// The file of a library.
#[derive(Clone, Debug)]
pub struct LibraryFile {
    pub bytes: Vec<u8>,
    /// Where the address of each imported function is once the library is
    /// loaded, from its beginning on.
    pub imports_at: Vec<u32>,
}

impl LibraryBuilder {
    /// A library whose code at `entry` runs when it is loaded and unloaded.
    #[must_use]
    pub fn new(machine: Machine, name: impl Into<String>, entry: Vec<u8>) -> Self {
        Self {
            machine,
            name: name.into(),
            entry,
            exports: Vec::new(),
            imports: Vec::new(),
            version: None,
        }
    }

    /// Has the file tell programs its version.
    #[must_use]
    pub fn version(mut self, version: [u16; 4]) -> Self {
        self.version = Some(version);
        self
    }

    #[must_use]
    pub fn exports(mut self, exports: impl IntoIterator<Item = LibraryExport>) -> Self {
        self.exports.extend(exports);
        self
    }

    #[must_use]
    pub fn imports(mut self, library: &'static str, functions: &[&'static str]) -> Self {
        self.imports.push((library, functions.to_vec()));
        self
    }

    fn write_exports(&self, section: &mut Bytes) -> Place {
        let first = self.exports.iter().map(|export| export.ordinal).min();
        let last = self.exports.iter().map(|export| export.ordinal).max();
        let (Some(first), Some(last)) = (first, last) else {
            return [0; 2];
        };
        let mut functions = vec![0; usize::from(last - first) + 1];
        for export in &self.exports {
            functions[usize::from(export.ordinal - first)] = section.code(&export.code);
        }
        let names = self.exports.iter();
        let names = names.filter_map(|export| Some((export.name?, export.ordinal - first)));
        section.exports(&self.name, first, &functions, names.collect())
    }

    fn write_imports(&self, section: &mut Bytes) -> (Place, Vec<u32>) {
        const HINT: u16 = 0;
        if self.imports.is_empty() {
            return ([0; 2], Vec::new());
        }
        let width = if self.machine == Machine::X86 { 4 } else { 8 };
        let mut places = Vec::new();
        let mut descriptors = Vec::new();
        for (library, functions) in &self.imports {
            let library = section.text(library);
            let names: Vec<_> = functions
                .iter()
                .map(|name| {
                    let at = section.align_to(2);
                    section.short(HINT).text(name);
                    at
                })
                .collect();
            let tables = [(); 2].map(|()| {
                let at = section.align();
                for name in &names {
                    section.address(self.machine, u64::from(*name));
                }
                section.address(self.machine, 0);
                at
            });
            places.extend((0..names.len() as u32).map(|index| tables[1] + index * width));
            descriptors.extend([tables[0], 0, 0, library, tables[1]]);
        }
        (section.imports(&descriptors), places)
    }

    /// Writes the file.
    #[must_use]
    pub fn build(&self) -> LibraryFile {
        const WINDOWS_INTERFACE: u16 = 2;
        const MOVABLE_AND_NO_EXECUTE: u16 = 0x0140;
        const HIGH_ADDRESSES: u16 = 0x0020;
        const CODE_READ_WRITE_EXECUTE: u32 = 0xe000_0020;
        const HEADERS_LEN: u32 = FILE_UNIT * 2;
        const STACK_AND_HEAP: [u64; 4] = [0x10_0000, 0x1000, 0x10_0000, 0x1000];
        let mut section = Bytes::starting_at(PAGE);
        let entry = section.code(&self.entry);
        let exports = self.write_exports(&mut section);
        let (imports, imports_at) = self.write_imports(&mut section);
        let version = self.version;
        let resources = version.map_or([0; 2], |version| section.version(&self.name, version));
        let section_len = section.bytes.len() as u32;
        let file_len = section_len.next_multiple_of(FILE_UNIT);
        let (kind, traits, base) = match self.machine {
            Machine::X86 => (0x2102, 0, 0x1000_0000),
            Machine::X64 => (0x2022, HIGH_ADDRESSES, 0x1_8000_0000),
        };
        let mut bytes = ImageHeader {
            machine: self.machine,
            kind,
            subsystem: WINDOWS_INTERFACE,
            traits: MOVABLE_AND_NO_EXECUTE | traits,
            base,
            entry,
            code: [PAGE, file_len],
            file_unit: FILE_UNIT,
            image_len: PAGE + section_len.next_multiple_of(PAGE),
            headers_len: HEADERS_LEN,
            stack_and_heap: STACK_AND_HEAP,
            directories: [exports, imports, resources],
            sections: &[SectionHeader {
                name: *b".text\0\0\0",
                address: PAGE,
                len: section_len,
                file: [HEADERS_LEN, file_len],
                traits: CODE_READ_WRITE_EXECUTE,
            }],
        }
        .write();
        bytes.extend(section.bytes);
        bytes.resize((HEADERS_LEN + file_len) as usize, 0);
        LibraryFile { bytes, imports_at }
    }
}
