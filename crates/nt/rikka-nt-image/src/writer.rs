use crate::Machine;
use crate::version::describe;

pub(crate) const PAGE: u32 = 0x1000;
const PE_AT: usize = 0x80;
const ALIGNMENT: usize = 16;
const DIRECTORY_COUNT: usize = 16;

pub(crate) type Place = [u32; 2];

#[derive(Debug)]
pub(crate) struct Bytes {
    pub(crate) bytes: Vec<u8>,
    start: u32,
}

impl Bytes {
    pub(crate) fn starting_at(start: u32) -> Self {
        Self {
            bytes: Vec::new(),
            start,
        }
    }

    pub(crate) fn short(&mut self, value: u16) -> &mut Self {
        self.bytes.extend(value.to_le_bytes());
        self
    }

    pub(crate) fn halves(&mut self, values: &[u32]) -> &mut Self {
        self.bytes
            .extend(values.iter().flat_map(|value| value.to_le_bytes()));
        self
    }

    pub(crate) fn address(&mut self, machine: Machine, value: u64) -> &mut Self {
        if machine == Machine::X86 {
            return self.halves(&[value as u32]);
        }
        self.bytes.extend(value.to_le_bytes());
        self
    }

    pub(crate) fn next(&self) -> u32 {
        self.start + self.bytes.len() as u32
    }

    pub(crate) fn align(&mut self) -> u32 {
        self.align_to(ALIGNMENT)
    }

    pub(crate) fn align_to(&mut self, alignment: usize) -> u32 {
        self.bytes
            .resize(self.bytes.len().next_multiple_of(alignment), 0);
        self.next()
    }

    pub(crate) fn text(&mut self, text: &str) -> u32 {
        let at = self.next();
        self.bytes.extend(text.as_bytes());
        self.bytes.push(0);
        at
    }

    pub(crate) fn code(&mut self, code: &[u8]) -> u32 {
        let at = self.align();
        self.bytes.extend(code);
        at
    }

    fn since(&self, start: u32) -> Place {
        [start, self.next() - start]
    }

    pub(crate) fn exports(
        &mut self,
        library: &str,
        first: u16,
        functions: &[u32],
        mut names: Vec<(&str, u16)>,
    ) -> Place {
        const DIRECTORY_LEN: u32 = 40;
        const ENTRY_LEN: u32 = size_of::<u32>() as u32;
        names.sort_unstable();
        let texts: Vec<_> = names.iter().map(|(name, _)| self.text(name)).collect();
        let library = self.text(library);
        let start = self.align();
        let functions_at = start + DIRECTORY_LEN;
        let names_at = functions_at + functions.len() as u32 * ENTRY_LEN;
        let ordinals_at = names_at + names.len() as u32 * ENTRY_LEN;
        self.halves(&[0, 0, 0, library, first.into()]);
        self.halves(&[functions.len() as u32, names.len() as u32]);
        self.halves(&[functions_at, names_at, ordinals_at]);
        self.halves(functions).halves(&texts);
        for (_, index) in &names {
            self.short(*index);
        }
        self.since(start)
    }

    pub(crate) fn imports(&mut self, descriptors: &[u32]) -> Place {
        let start = self.align();
        self.halves(descriptors).halves(&[0; 5]);
        self.since(start)
    }

    pub(crate) fn version(&mut self, name: &str, version: [u16; 4]) -> Place {
        const VERSIONS: u32 = 16;
        const NUMBER: u32 = 1;
        const ENGLISH: u32 = 0x0409;
        const IS_DIRECTORY: u32 = 1 << 31;
        const DIRECTORY_LEN: u32 = 24;
        const ONE_NUMBER: u32 = 1 << 16;
        const HEAD_LEN: u32 = 96;
        let described = describe(name, version);
        let start = self.align();
        for (level, number) in (1..).zip([VERSIONS, NUMBER, ENGLISH]) {
            let next = level * DIRECTORY_LEN;
            let kind = if number == ENGLISH { 0 } else { IS_DIRECTORY };
            self.halves(&[0, 0, 0, ONE_NUMBER, number, next | kind]);
        }
        self.halves(&[start + HEAD_LEN, described.len() as u32, 0, 0]);
        self.code(&described);
        self.since(start)
    }
}

pub(crate) struct SectionHeader {
    pub(crate) name: [u8; 8],
    pub(crate) address: u32,
    pub(crate) len: u32,
    pub(crate) file: Place,
    pub(crate) traits: u32,
}

pub(crate) struct ImageHeader<'a> {
    pub(crate) machine: Machine,
    pub(crate) kind: u16,
    pub(crate) subsystem: u16,
    pub(crate) traits: u16,
    pub(crate) base: u64,
    pub(crate) entry: u32,
    pub(crate) code: Place,
    pub(crate) file_unit: u32,
    pub(crate) image_len: u32,
    pub(crate) headers_len: u32,
    pub(crate) stack_and_heap: [u64; 4],
    pub(crate) directories: [Place; 3],
    pub(crate) sections: &'a [SectionHeader],
}

impl ImageHeader<'_> {
    pub(crate) fn write(&self) -> Vec<u8> {
        const WINDOWS_10: u32 = 10;
        const WINDOWS_VISTA: u32 = 6;
        const LINKER_VERSION: u16 = 14;
        let is_narrow = self.machine == Machine::X86;
        let (optional_len, magic) = if is_narrow {
            (224, 0x10b)
        } else {
            (240, 0x20b)
        };
        let [code_at, code_len] = self.code;
        let mut file = Bytes::starting_at(0);
        file.bytes.extend(b"MZ");
        file.bytes.resize(0x3c, 0);
        file.halves(&[PE_AT as u32]);
        file.bytes.resize(PE_AT, 0);
        file.bytes.extend(b"PE\0\0");
        file.short(self.machine.code())
            .short(self.sections.len() as u16)
            .halves(&[0, 0, 0]);
        file.short(optional_len)
            .short(self.kind)
            .short(magic)
            .short(LINKER_VERSION);
        file.halves(&[code_len, 0, 0, self.entry, code_at]);
        if is_narrow {
            file.halves(&[0]);
        }
        file.address(self.machine, self.base)
            .halves(&[PAGE, self.file_unit, WINDOWS_10, 0, WINDOWS_VISTA, 0])
            .halves(&[self.image_len, self.headers_len, 0]);
        file.short(self.subsystem).short(self.traits);
        for len in self.stack_and_heap {
            file.address(self.machine, len);
        }
        file.halves(&[0, DIRECTORY_COUNT as u32]);
        for directory in &self.directories {
            file.halves(directory);
        }
        file.halves(&[0; 2 * (DIRECTORY_COUNT - 3)]);
        for section in self.sections {
            let [file_at, file_len] = section.file;
            file.bytes.extend(section.name);
            file.halves(&[section.len, section.address, file_len, file_at])
                .halves(&[0, 0, 0, section.traits]);
        }
        file.bytes.resize(self.headers_len as usize, 0);
        file.bytes
    }
}
