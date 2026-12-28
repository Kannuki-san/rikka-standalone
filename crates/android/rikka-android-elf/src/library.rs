use std::collections::HashMap;

use crate::image::Machine;
use crate::{Error, Result};

const PAGE: usize = 0x4000;
const HEADER_LEN: usize = 64;
const SEGMENT_LEN: usize = 56;
const SECTION_LEN: usize = 64;
const SYMBOL_LEN: usize = 24;
const RELOCATION_LEN: usize = 24;
const DYNAMIC_LEN: usize = 16;
const STUB_LEN: usize = 16;

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const INTERPRETER: u32 = 3;
const HEADERS: u32 = 6;
const STACK: u32 = 0x6474_e551;
const GLOBAL_FUNCTION: u8 = 1 << 4 | 2;
const GLOBAL_OBJECT: u8 = 1 << 4 | 1;
const GLOBAL: u8 = 1 << 4;
const TEXT_SECTION: u16 = 3;
const DATA_SECTION: u16 = 4;

const NEEDED: u64 = 1;
const HASH: u64 = 4;
const STRINGS: u64 = 5;
const SYMBOLS: u64 = 6;
const RELOCATIONS: u64 = 7;
const RELOCATIONS_LEN: u64 = 8;
const RELOCATION_SIZE: u64 = 9;
const STRINGS_LEN: u64 = 10;
const SYMBOL_SIZE: u64 = 11;
const INITIALIZER: u64 = 12;
const NAME: u64 = 14;
const BIND_NOW: u64 = 24;

/// A word of an exported object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    Value(u64),
    /// The address of another symbol of the library.
    Address(String),
    /// The address of a text that ends with a zero byte.
    Text(String),
    /// The address of a symbol another library exports.
    Import(String),
}

/// How the functions of a library reach whoever answers them. It also says
/// which machine the library is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// For 64-bit x86: they jump to the address that lies at a fixed place in
    /// the lowest 2 GiB, with their number in `r11`.
    Gate(u32),
    /// For ARM64: they halt with this number. Behind the instruction follow
    /// three words of 32 bits: the number of the function, and how far away
    /// from the instruction the names of the function and of its library lie.
    Halt(u16),
}

impl Door {
    const fn machine(self) -> u16 {
        match self {
            Self::Gate(_) => Machine::X86_64.number(),
            Self::Halt(_) => Machine::Arm64.number(),
        }
    }

    /// The kinds of relocations for an address within and one of another
    /// library.
    const fn relocations(self) -> [u64; 2] {
        match self {
            Self::Gate(_) => [8, 1],
            Self::Halt(_) => [1027, 257],
        }
    }

    fn stub(self, number: u32, name: i32, library: i32) -> [u8; STUB_LEN] {
        const HALT: u32 = 0xd440_0000;
        const TRAP: u8 = 0xcc;
        let mut stub = [TRAP; STUB_LEN];
        match self {
            Self::Gate(gate) => {
                stub[..2].copy_from_slice(&[0x41, 0xbb]);
                stub[2..6].copy_from_slice(&number.to_le_bytes());
                stub[6..9].copy_from_slice(&[0xff, 0x24, 0x25]);
                stub[9..13].copy_from_slice(&gate.to_le_bytes());
            }
            Self::Halt(halt) => {
                let instruction = HALT | u32::from(halt) << 5;
                stub[..4].copy_from_slice(&instruction.to_le_bytes());
                stub[4..8].copy_from_slice(&number.to_le_bytes());
                stub[8..12].copy_from_slice(&name.to_le_bytes());
                stub[12..].copy_from_slice(&library.to_le_bytes());
            }
        }
        stub
    }
}

#[derive(Clone, Debug)]
enum Number {
    Value(u32),
    DistanceTo(String),
}

#[derive(Clone, Debug)]
struct Program {
    entry: String,
    interpreter: String,
}

/// A shared library or a program to be written, whose functions are answered
/// by somebody else.
#[derive(Clone, Debug)]
pub struct Library {
    name: String,
    door: Door,
    needed: Vec<String>,
    functions: Vec<(String, Number)>,
    objects: Vec<(String, Vec<Word>)>,
    initializer: Option<String>,
    program: Option<Program>,
}

impl Library {
    /// Begins a library that programs find by `name`.
    #[must_use]
    pub fn new(name: impl Into<String>, door: Door) -> Self {
        Self {
            name: name.into(),
            door,
            needed: Vec::new(),
            functions: Vec::new(),
            objects: Vec::new(),
            initializer: None,
            program: None,
        }
    }

    /// Has another library loaded with this one.
    #[must_use]
    pub fn needs(mut self, library: impl Into<String>) -> Self {
        self.needed.push(library.into());
        self
    }

    /// Exports a function with a number.
    #[must_use]
    pub fn function(mut self, name: impl Into<String>, number: u32) -> Self {
        self.functions.push((name.into(), Number::Value(number)));
        self
    }

    /// Exports an object made of whole words.
    #[must_use]
    pub fn object(mut self, name: impl Into<String>, words: Vec<Word>) -> Self {
        self.objects.push((name.into(), words));
        self
    }

    /// Exports a function whose number is how far away from it an object lies.
    #[must_use]
    pub fn function_near(mut self, name: impl Into<String>, object: impl Into<String>) -> Self {
        self.functions
            .push((name.into(), Number::DistanceTo(object.into())));
        self
    }

    /// Has dynamic linkers call one of the functions before anybody else uses
    /// the library.
    #[must_use]
    pub fn initializer(mut self, name: impl Into<String>) -> Self {
        self.initializer = Some(name.into());
        self
    }

    /// Makes this a program that begins with one of its functions, once the
    /// interpreter has loaded what it needs.
    #[must_use]
    pub fn program(mut self, entry: impl Into<String>, interpreter: impl Into<String>) -> Self {
        self.program = Some(Program {
            entry: entry.into(),
            interpreter: interpreter.into(),
        });
        self
    }

    /// The bytes of the file.
    pub fn write(&self) -> Result<Vec<u8>> {
        Layout::new(self).write()
    }

    fn words(&self) -> impl Iterator<Item = &Word> {
        self.objects.iter().flat_map(|(_, words)| words)
    }

    fn imports(&self) -> Vec<&str> {
        let mut imports: Vec<&str> = Vec::new();
        for word in self.words() {
            if let Word::Import(name) = word
                && !imports.contains(&name.as_str())
            {
                imports.push(name);
            }
        }
        imports
    }
}

/// Where everything lies in the file, which is where it lies in memory too.
struct Layout<'a> {
    library: &'a Library,
    strings: Strings,
    imports: Vec<&'a str>,
    symbol_count: usize,
    segment_count: usize,
    symbols_at: usize,
    hash_at: usize,
    relocations_at: usize,
    relocations_len: usize,
    strings_at: usize,
    text_at: usize,
    text_end: usize,
    data_at: usize,
    objects_at: usize,
    data_end: usize,
    /// The addresses of all symbols of the library.
    addresses: HashMap<&'a str, usize>,
}

impl<'a> Layout<'a> {
    fn new(library: &'a Library) -> Self {
        let imports = library.imports();
        let mut strings = Strings::default();
        strings.add(&library.name);
        for text in library.needed.iter().map(String::as_str).chain(imports.iter().copied()) {
            strings.add(text);
        }
        for (name, _) in &library.functions {
            strings.add(name);
        }
        for (name, words) in &library.objects {
            strings.add(name);
            for word in words {
                if let Word::Text(text) = word {
                    strings.add(text);
                }
            }
        }
        if let Some(program) = &library.program {
            strings.add(&program.interpreter);
        }
        let symbol_count = 1 + imports.len() + library.functions.len() + library.objects.len();
        let segment_count = if library.program.is_some() { 7 } else { 5 };
        let symbols_at = HEADER_LEN + segment_count * SEGMENT_LEN;
        let hash_at = symbols_at + symbol_count * SYMBOL_LEN;
        let hash_len = (2 + 2 * symbol_count) * 4;
        let relocations_at = (hash_at + hash_len).next_multiple_of(8);
        let relocation_count = library
            .words()
            .filter(|word| !matches!(word, Word::Value(_)))
            .count();
        let relocations_len = relocation_count * RELOCATION_LEN;
        let strings_at = relocations_at + relocations_len;
        let text_at = (strings_at + strings.bytes.len()).next_multiple_of(PAGE);
        let text_end = text_at + (library.functions.len() * STUB_LEN).max(1);
        let data_at = text_end.next_multiple_of(PAGE);
        let dynamic_count = 11 + library.needed.len() + usize::from(library.initializer.is_some());
        let objects_at = data_at + dynamic_count * DYNAMIC_LEN;
        let mut addresses = HashMap::new();
        for (index, (name, _)) in library.functions.iter().enumerate() {
            addresses.insert(name.as_str(), text_at + index * STUB_LEN);
        }
        let mut data_end = objects_at;
        for (name, words) in &library.objects {
            addresses.insert(name.as_str(), data_end);
            data_end += words.len() * 8;
        }
        Self {
            library,
            strings,
            imports,
            symbol_count,
            segment_count,
            symbols_at,
            hash_at,
            relocations_at,
            relocations_len,
            strings_at,
            text_at,
            text_end,
            data_at,
            objects_at,
            data_end,
            addresses,
        }
    }

    fn address(&self, name: &str) -> Result<usize> {
        let address = self.addresses.get(name).copied();
        address.ok_or_else(|| Error::Symbol(name.to_owned()))
    }

    fn text_address(&self, text: &str) -> usize {
        self.strings_at + self.strings.find(text)
    }

    fn write(&self) -> Result<Vec<u8>> {
        let (objects, relocations) = self.objects()?;
        let mut file = self.header()?;
        file.extend(self.segments());
        file.extend(self.symbols());
        file.extend(self.hash_table());
        file.resize(self.relocations_at, 0);
        file.extend(relocations);
        file.extend(&self.strings.bytes);
        file.resize(self.text_at, 0);
        file.extend(self.text()?);
        file.resize(self.data_at, 0);
        file.extend(self.dynamic()?);
        file.extend(objects);
        file.resize(self.data_end.next_multiple_of(8), 0);
        file.extend(self.sections());
        Ok(file)
    }

    fn header(&self) -> Result<Vec<u8>> {
        const SECTIONS: usize = 6;
        const NAMES: usize = 5;
        let entry = match &self.library.program {
            Some(program) => self.address(&program.entry)?,
            None => 0,
        };
        let sections_at = self.data_end.next_multiple_of(8);
        let mut header = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        header.extend(halves([3, self.library.door.machine()]));
        header.extend(1_u32.to_le_bytes());
        header.extend(longs([entry, HEADER_LEN, sections_at]));
        header.extend(0_u32.to_le_bytes());
        let sizes = [HEADER_LEN, SEGMENT_LEN, self.segment_count, SECTION_LEN, SECTIONS, NAMES];
        header.extend(halves(sizes.map(|size| size as u16)));
        Ok(header)
    }

    fn segments(&self) -> Vec<u8> {
        let read_end = self.strings_at + self.strings.bytes.len();
        let dynamic_len = self.objects_at - self.data_at;
        let headers_len = self.segment_count * SEGMENT_LEN;
        let mut segments = Vec::new();
        if let Some(program) = &self.library.program {
            let interpreter = &program.interpreter;
            segments.push((HEADERS, 4_u32, HEADER_LEN, headers_len));
            let at = self.text_address(interpreter);
            segments.push((INTERPRETER, 4, at, interpreter.len() + 1));
        }
        segments.extend([
            (LOAD, 4, 0, read_end),
            (LOAD, 5, self.text_at, self.text_end - self.text_at),
            (LOAD, 6, self.data_at, self.data_end - self.data_at),
            (DYNAMIC, 6, self.data_at, dynamic_len),
            (STACK, 6, 0, 0),
        ]);
        let mut bytes = Vec::new();
        for (kind, flags, at, len) in segments {
            let align = if kind == LOAD { PAGE } else { 8 };
            bytes.extend(kind.to_le_bytes());
            bytes.extend(flags.to_le_bytes());
            bytes.extend(longs([at, at, at, len, len, align]));
        }
        bytes
    }

    fn symbols(&self) -> Vec<u8> {
        let mut symbols = vec![0; SYMBOL_LEN];
        let mut add = |name: &str, kind, section: u16, address: usize, len: usize| {
            symbols.extend((self.strings.find(name) as u32).to_le_bytes());
            symbols.extend([kind, 0]);
            symbols.extend(section.to_le_bytes());
            symbols.extend(longs([address, len]));
        };
        for name in &self.imports {
            add(name, GLOBAL, 0, 0, 0);
        }
        for (name, _) in &self.library.functions {
            let address = self.addresses[name.as_str()];
            add(name, GLOBAL_FUNCTION, TEXT_SECTION, address, STUB_LEN);
        }
        for (name, words) in &self.library.objects {
            let address = self.addresses[name.as_str()];
            add(name, GLOBAL_OBJECT, DATA_SECTION, address, words.len() * 8);
        }
        symbols
    }

    fn hash_table(&self) -> Vec<u8> {
        let count = self.symbol_count;
        let functions = self.library.functions.iter().map(|(name, _)| name);
        let objects = self.library.objects.iter().map(|(name, _)| name);
        let first = 1 + self.imports.len();
        let mut heads = vec![0; count];
        let mut nexts = vec![0; count];
        for (index, name) in functions.chain(objects).enumerate() {
            let index = first + index;
            let head = &mut heads[hash(name) as usize % count];
            nexts[index] = std::mem::replace(head, index as u32);
        }
        let counts = [count as u32; 2];
        let words = counts.into_iter().chain(heads).chain(nexts);
        words.flat_map(u32::to_le_bytes).collect()
    }

    /// The words of all objects, and how they change with where the library
    /// lies.
    fn objects(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let [relative, import] = self.library.door.relocations();
        let mut objects = Vec::new();
        let mut relocations = Vec::new();
        for word in self.library.words() {
            let at = self.objects_at + objects.len();
            let (kind, target) = match word {
                Word::Value(value) => {
                    objects.extend(value.to_le_bytes());
                    continue;
                }
                Word::Address(name) => (relative, self.address(name)?),
                Word::Text(text) => (relative, self.text_address(text)),
                Word::Import(name) => {
                    let index = self.imports.iter().position(|import| import == name);
                    let symbol = 1 + index.unwrap_or_default() as u64;
                    (symbol << 32 | import, 0)
                }
            };
            relocations.extend(longs([at, kind as usize, target]));
            objects.extend(longs([target]));
        }
        debug_assert_eq!(relocations.len(), self.relocations_len);
        Ok((objects, relocations))
    }

    fn text(&self) -> Result<Vec<u8>> {
        let mut text = Vec::new();
        for (name, number) in &self.library.functions {
            let address = self.text_at + text.len();
            let distance = |to: usize| to as i32 - address as i32;
            let number = match number {
                Number::Value(number) => *number,
                Number::DistanceTo(object) => distance(self.address(object)?) as u32,
            };
            let names = [name, &self.library.name].map(|name| distance(self.text_address(name)));
            text.extend(self.library.door.stub(number, names[0], names[1]));
        }
        Ok(text)
    }

    fn dynamic(&self) -> Result<Vec<u8>> {
        let library = self.library;
        let name = |name: &str| self.strings.find(name);
        let mut entries = vec![(NAME, name(&library.name))];
        entries.extend(library.needed.iter().map(|needed| (NEEDED, name(needed))));
        if let Some(initializer) = &library.initializer {
            entries.push((INITIALIZER, self.address(initializer)?));
        }
        entries.extend([
            (HASH, self.hash_at),
            (STRINGS, self.strings_at),
            (SYMBOLS, self.symbols_at),
            (STRINGS_LEN, self.strings.bytes.len()),
            (SYMBOL_SIZE, SYMBOL_LEN),
            (RELOCATIONS, self.relocations_at),
            (RELOCATIONS_LEN, self.relocations_len),
            (RELOCATION_SIZE, RELOCATION_LEN),
            (BIND_NOW, 0),
            (0, 0),
        ]);
        let words = entries.into_iter().flat_map(|(tag, value)| [tag, value as u64]);
        Ok(words.flat_map(u64::to_le_bytes).collect())
    }

    fn sections(&self) -> Vec<u8> {
        const FLAG_WRITE: usize = 1;
        const FLAG_LOADED: usize = 2;
        const FLAG_CODE: usize = 4;
        const LOCAL_SYMBOLS: u32 = 1;
        let mut bytes = Vec::new();
        let mut add = |kind: u32, flags: usize, at: usize, len: usize, link: u32, each: usize| {
            const SYMBOLS: u32 = 11;
            bytes.extend([0, kind].into_iter().flat_map(u32::to_le_bytes));
            bytes.extend(longs([flags, at, at, len]));
            let info = if kind == SYMBOLS { LOCAL_SYMBOLS } else { 0 };
            bytes.extend([link, info].into_iter().flat_map(u32::to_le_bytes));
            bytes.extend(longs([8, each]));
        };
        let symbols_len = self.symbol_count * SYMBOL_LEN;
        let text_len = self.text_end - self.text_at;
        let data = FLAG_WRITE | FLAG_LOADED;
        let objects_len = self.data_end - self.objects_at;
        let dynamic_len = self.objects_at - self.data_at;
        add(0, 0, 0, 0, 0, 0);
        add(3, FLAG_LOADED, self.strings_at, self.strings.bytes.len(), 0, 0);
        add(11, FLAG_LOADED, self.symbols_at, symbols_len, 1, SYMBOL_LEN);
        add(1, FLAG_LOADED | FLAG_CODE, self.text_at, text_len, 0, 0);
        add(1, data, self.objects_at, objects_len, 0, 0);
        add(6, data, self.data_at, dynamic_len, 1, DYNAMIC_LEN);
        bytes
    }
}

fn halves<const LEN: usize>(values: [u16; LEN]) -> impl Iterator<Item = u8> {
    values.into_iter().flat_map(u16::to_le_bytes)
}

fn longs<const LEN: usize>(values: [usize; LEN]) -> impl Iterator<Item = u8> {
    values
        .into_iter()
        .flat_map(|value| (value as u64).to_le_bytes())
}

/// Texts that end with a zero byte, each of which is there once.
struct Strings {
    bytes: Vec<u8>,
    places: HashMap<String, usize>,
}

impl Default for Strings {
    fn default() -> Self {
        Self {
            bytes: vec![0],
            places: HashMap::new(),
        }
    }
}

impl Strings {
    fn add(&mut self, text: &str) {
        if !self.places.contains_key(text) {
            self.places.insert(text.to_owned(), self.bytes.len());
            self.bytes.extend(text.as_bytes());
            self.bytes.push(0);
        }
    }

    fn find(&self, text: &str) -> usize {
        self.places[text]
    }
}

fn hash(name: &str) -> u32 {
    name.bytes().fold(0, |hash: u32, byte| {
        let hash = (hash << 4).wrapping_add(byte.into());
        let high = hash & 0xf000_0000;
        (hash ^ high >> 24) & !high
    })
}
