use crate::Machine;
use crate::version::describe;

const PAGE: u32 = 0x1000;
const FILE_UNIT: u32 = 0x200;
const PE_AT: usize = 0x80;
const ALIGNMENT: usize = 16;
const DIRECTORY_COUNT: usize = 16;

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

#[derive(Debug, Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn short(&mut self, value: u16) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }

    fn halves(&mut self, values: &[u32]) -> &mut Self {
        self.0
            .extend(values.iter().flat_map(|value| value.to_le_bytes()));
        self
    }

    fn address(&mut self, machine: Machine, value: u64) -> &mut Self {
        if machine == Machine::X86 {
            return self.halves(&[value as u32]);
        }
        self.0.extend(value.to_le_bytes());
        self
    }

    fn next(&self) -> u32 {
        PAGE + self.0.len() as u32
    }

    fn align(&mut self) -> u32 {
        self.0.resize(self.0.len().next_multiple_of(ALIGNMENT), 0);
        self.next()
    }

    fn text(&mut self, text: &str) -> u32 {
        let at = self.next();
        self.0.extend(text.as_bytes());
        self.0.push(0);
        at
    }

    fn code(&mut self, code: &[u8]) -> u32 {
        let at = self.align();
        self.0.extend(code);
        at
    }
}

type Place = [u32; 2];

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
        let mut names: Vec<_> = self
            .exports
            .iter()
            .filter_map(|export| Some((export.name?, export.ordinal - first)))
            .collect();
        names.sort_unstable();
        let texts: Vec<_> = names.iter().map(|(name, _)| section.text(name)).collect();
        let library = section.text(&self.name);
        const DIRECTORY_LEN: u32 = 40;
        const ENTRY_LEN: u32 = size_of::<u32>() as u32;
        let start = section.align();
        let functions_at = start + DIRECTORY_LEN;
        let names_at = functions_at + functions.len() as u32 * ENTRY_LEN;
        let ordinals_at = names_at + names.len() as u32 * ENTRY_LEN;
        section.halves(&[0, 0, 0, library, first.into()]);
        section.halves(&[functions.len() as u32, names.len() as u32]);
        section.halves(&[functions_at, names_at, ordinals_at]);
        section.halves(&functions).halves(&texts);
        for (_, ordinal) in &names {
            section.short(*ordinal);
        }
        [start, section.next() - start]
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
                    section.0.resize(section.0.len().next_multiple_of(2), 0);
                    let at = section.next();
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
        let start = section.align();
        section.halves(&descriptors).halves(&[0; 5]);
        ([start, section.next() - start], places)
    }

    fn write_resources(&self, section: &mut Bytes) -> Place {
        const VERSIONS: u32 = 16;
        const NUMBER: u32 = 1;
        const ENGLISH: u32 = 0x0409;
        const IS_DIRECTORY: u32 = 1 << 31;
        const DIRECTORY_LEN: u32 = 24;
        const ONE_NUMBER: u32 = 1 << 16;
        const HEAD_LEN: u32 = 96;
        let Some(version) = self.version else {
            return [0; 2];
        };
        let described = describe(&self.name, version);
        let start = section.align();
        for (level, number) in (1..).zip([VERSIONS, NUMBER, ENGLISH]) {
            let next = level * DIRECTORY_LEN;
            let kind = if number == ENGLISH { 0 } else { IS_DIRECTORY };
            section.halves(&[0, 0, 0, ONE_NUMBER, number, next | kind]);
        }
        section.halves(&[start + HEAD_LEN, described.len() as u32, 0, 0]);
        section.code(&described);
        [start, section.next() - start]
    }

    /// Writes the file.
    #[must_use]
    pub fn build(&self) -> LibraryFile {
        const WINDOWS_INTERFACE: u16 = 2;
        const MOVABLE_AND_NO_EXECUTE: u16 = 0x0140;
        const WINDOWS_10: u32 = 10;
        const WINDOWS_VISTA: u32 = 6;
        const HIGH_ADDRESSES: u16 = 0x0020;
        const CODE_READ_WRITE_EXECUTE: u32 = 0xe000_0020;
        const STACK_AND_HEAP: [u64; 4] = [0x10_0000, 0x1000, 0x10_0000, 0x1000];
        let is_narrow = self.machine == Machine::X86;
        let mut section = Bytes::default();
        let entry = section.code(&self.entry);
        let exports = self.write_exports(&mut section);
        let (imports, imports_at) = self.write_imports(&mut section);
        let resources = self.write_resources(&mut section);
        let section_len = section.0.len() as u32;
        let file_len = section_len.next_multiple_of(FILE_UNIT);
        let image_len = PAGE + section_len.next_multiple_of(PAGE);
        let (machine, optional_len, kind, magic, base) = if is_narrow {
            (0x014c, 224, 0x2102, 0x10b, 0x1000_0000)
        } else {
            (0x8664, 240, 0x2022, 0x20b, 0x1_8000_0000)
        };
        let mut file = Bytes::default();
        file.0.extend(b"MZ");
        file.0.resize(0x3c, 0);
        file.halves(&[PE_AT as u32]);
        file.0.resize(PE_AT, 0);
        file.0.extend(b"PE\0\0");
        file.short(machine).short(1).halves(&[0, 0, 0]);
        file.short(optional_len).short(kind).short(magic).short(14);
        file.halves(&[file_len, 0, 0, entry, PAGE]);
        if is_narrow {
            file.halves(&[0]);
        }
        file.address(self.machine, base)
            .halves(&[PAGE, FILE_UNIT, WINDOWS_10, 0, WINDOWS_VISTA, 0])
            .halves(&[image_len, FILE_UNIT * 2, 0]);
        let traits = if is_narrow { 0 } else { HIGH_ADDRESSES };
        file.short(WINDOWS_INTERFACE)
            .short(MOVABLE_AND_NO_EXECUTE | traits);
        for len in STACK_AND_HEAP {
            file.address(self.machine, len);
        }
        file.halves(&[0, DIRECTORY_COUNT as u32]);
        file.halves(&exports).halves(&imports).halves(&resources);
        file.halves(&[0; 2 * (DIRECTORY_COUNT - 3)]);
        file.0.extend(b".text\0\0\0");
        file.halves(&[section_len, PAGE, file_len, FILE_UNIT * 2, 0, 0, 0]);
        file.halves(&[CODE_READ_WRITE_EXECUTE]);
        file.0.resize(FILE_UNIT as usize * 2, 0);
        file.0.extend(section.0);
        file.0.resize((FILE_UNIT * 2 + file_len) as usize, 0);
        LibraryFile {
            bytes: file.0,
            imports_at,
        }
    }
}
