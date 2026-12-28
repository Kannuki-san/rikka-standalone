use std::collections::HashMap;

use crate::{Error, Result};

const PAGE: usize = 0x4000;
const HEADER_LEN: usize = 64;
const SEGMENT_LEN: usize = 56;
const SEGMENT_COUNT: usize = 5;
const SECTION_LEN: usize = 64;
const SYMBOL_LEN: usize = 24;
const RELOCATION_LEN: usize = 24;
const STUB_LEN: usize = 16;

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const STACK: u32 = 0x6474_e551;
const RELATIVE: u64 = 8;
const GLOBAL_FUNCTION: u8 = 1 << 4 | 2;
const GLOBAL_OBJECT: u8 = 1 << 4 | 1;
const TEXT_SECTION: u16 = 3;
const DATA_SECTION: u16 = 4;

/// A word of an exported object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    Value(u64),
    /// The address of another symbol of the library.
    Address(String),
    /// The address of a text that ends with a zero byte.
    Text(String),
}

/// A shared library to be written. Its functions hand their number to one
/// gate, whose address lies at a fixed place in the lowest 2 GiB.
#[derive(Clone, Debug)]
pub struct Library {
    name: String,
    gate: u32,
    functions: Vec<(String, u32)>,
    objects: Vec<(String, Vec<Word>)>,
}

impl Library {
    /// Begins a library that programs find by `name`, whose functions jump to
    /// the address that lies at `gate`.
    #[must_use]
    pub fn new(name: impl Into<String>, gate: u32) -> Self {
        Self {
            name: name.into(),
            gate,
            functions: Vec::new(),
            objects: Vec::new(),
        }
    }

    /// Exports a function, which enters the gate with `number` in `r11`.
    #[must_use]
    pub fn function(mut self, name: impl Into<String>, number: u32) -> Self {
        self.functions.push((name.into(), number));
        self
    }

    /// Exports an object made of whole words.
    #[must_use]
    pub fn object(mut self, name: impl Into<String>, words: Vec<Word>) -> Self {
        self.objects.push((name.into(), words));
        self
    }

    /// The bytes of the library's file.
    pub fn write(&self) -> Result<Vec<u8>> {
        let mut strings = Strings::default();
        let name = strings.add(&self.name);
        let symbol_count = 1 + self.functions.len() + self.objects.len();

        let symbols_at = HEADER_LEN + SEGMENT_COUNT * SEGMENT_LEN;
        let hash_at = symbols_at + symbol_count * SYMBOL_LEN;
        let hash_len = (2 + 1 + symbol_count) * 4;
        let relocations_at = (hash_at + hash_len).next_multiple_of(8);
        let relocation_count = self
            .objects
            .iter()
            .flat_map(|(_, words)| words)
            .filter(|word| !matches!(word, Word::Value(_)))
            .count();
        let strings_at = relocations_at + relocation_count * RELOCATION_LEN;

        let mut texts = HashMap::new();
        for word in self.objects.iter().flat_map(|(_, words)| words) {
            if let Word::Text(text) = word {
                let at = strings.add(text);
                texts.insert(text.as_str(), (strings_at + at) as u64);
            }
        }
        let names: Vec<usize> = self
            .functions
            .iter()
            .map(|(name, _)| name)
            .chain(self.objects.iter().map(|(name, _)| name))
            .map(|name| strings.add(name))
            .collect();

        let read_end = strings_at + strings.bytes.len();
        let text_at = read_end.next_multiple_of(PAGE);
        let text_end = text_at + (self.functions.len() * STUB_LEN).max(1);
        let data_at = text_end.next_multiple_of(PAGE);
        let dynamic_len = 11 * 16;
        let objects_at = data_at + dynamic_len;

        let mut symbols = vec![0; SYMBOL_LEN];
        let mut addresses = HashMap::new();
        let mut symbol = |name: &str, at: usize, kind, section: u16, address: usize, len: usize| {
            addresses.insert(name.to_owned(), address as u64);
            symbols.extend((at as u32).to_le_bytes());
            symbols.extend([kind, 0]);
            symbols.extend(section.to_le_bytes());
            symbols.extend((address as u64).to_le_bytes());
            symbols.extend((len as u64).to_le_bytes());
        };
        let mut text = Vec::new();
        for (index, (name, number)) in self.functions.iter().enumerate() {
            let address = text_at + text.len();
            symbol(
                name,
                names[index],
                GLOBAL_FUNCTION,
                TEXT_SECTION,
                address,
                STUB_LEN,
            );
            text.extend(self.stub(*number));
        }
        let mut object_at = objects_at;
        for (index, (name, words)) in self.objects.iter().enumerate() {
            let at = names[self.functions.len() + index];
            let len = words.len() * 8;
            symbol(name, at, GLOBAL_OBJECT, DATA_SECTION, object_at, len);
            object_at += len;
        }

        let mut objects = Vec::new();
        let mut relocations = Vec::new();
        for word in self.objects.iter().flat_map(|(_, words)| words) {
            let target = match word {
                Word::Value(value) => {
                    objects.extend(value.to_le_bytes());
                    continue;
                }
                Word::Address(name) => *addresses
                    .get(name)
                    .ok_or_else(|| Error::Symbol(name.clone()))?,
                Word::Text(text) => texts[text.as_str()],
            };
            let at = (objects_at + objects.len()) as u64;
            relocations.extend(
                [at, RELATIVE, target]
                    .into_iter()
                    .flat_map(u64::to_le_bytes),
            );
            objects.extend(target.to_le_bytes());
        }

        let dynamic = [
            (14, name),
            (4, hash_at),
            (5, strings_at),
            (6, symbols_at),
            (10, strings.bytes.len()),
            (11, SYMBOL_LEN),
            (7, relocations_at),
            (8, relocations.len()),
            (9, RELOCATION_LEN),
            (24, 0),
            (0, 0),
        ];
        let data_end = objects_at + objects.len();
        let sections_at = data_end.next_multiple_of(8);

        let mut file = Vec::with_capacity(sections_at + 6 * SECTION_LEN);
        file.extend([0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        file.extend([3, 62].into_iter().flat_map(u16::to_le_bytes));
        file.extend(1_u32.to_le_bytes());
        let places = [0, HEADER_LEN as u64, sections_at as u64];
        file.extend(places.into_iter().flat_map(u64::to_le_bytes));
        file.extend(0_u32.to_le_bytes());
        let sizes = [HEADER_LEN, SEGMENT_LEN, SEGMENT_COUNT, SECTION_LEN, 6, 5];
        file.extend(
            sizes
                .into_iter()
                .flat_map(|size| (size as u16).to_le_bytes()),
        );

        for (kind, flags, at, len) in [
            (LOAD, 4_u32, 0, read_end),
            (LOAD, 5, text_at, text_end - text_at),
            (LOAD, 6, data_at, data_end - data_at),
            (DYNAMIC, 6, data_at, dynamic_len),
            (STACK, 6, 0, 0),
        ] {
            let align = if kind == LOAD { PAGE } else { 8 };
            file.extend(kind.to_le_bytes());
            file.extend(flags.to_le_bytes());
            let words = [at, at, at, len, len, align];
            file.extend(
                words
                    .into_iter()
                    .flat_map(|word| (word as u64).to_le_bytes()),
            );
        }
        file.extend(symbols);
        file.extend(hash_table(symbol_count));
        file.resize(relocations_at, 0);
        file.extend(&relocations);
        file.extend(&strings.bytes);
        file.resize(text_at, 0);
        file.extend(text);
        file.resize(data_at, 0);
        for (tag, value) in dynamic {
            file.extend([tag, value as u64].into_iter().flat_map(u64::to_le_bytes));
        }
        file.extend(objects);
        file.resize(sections_at, 0);

        let mut section = |kind: u32, flags: u64, at: usize, len: usize, link: u32, each: usize| {
            file.extend([0, kind].into_iter().flat_map(u32::to_le_bytes));
            let words = [flags, at as u64, at as u64, len as u64];
            file.extend(words.into_iter().flat_map(u64::to_le_bytes));
            file.extend(
                [link, u32::from(kind == 11)]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            );
            file.extend([8, each as u64].into_iter().flat_map(u64::to_le_bytes));
        };
        section(0, 0, 0, 0, 0, 0);
        section(3, 2, strings_at, strings.bytes.len(), 0, 0);
        section(11, 2, symbols_at, symbol_count * SYMBOL_LEN, 1, SYMBOL_LEN);
        section(1, 6, text_at, text_end - text_at, 0, 0);
        section(1, 3, objects_at, data_end - objects_at, 0, 0);
        section(6, 3, data_at, dynamic_len, 1, 16);
        Ok(file)
    }

    fn stub(&self, number: u32) -> [u8; STUB_LEN] {
        let mut stub = [0xcc; STUB_LEN];
        stub[..2].copy_from_slice(&[0x41, 0xbb]);
        stub[2..6].copy_from_slice(&number.to_le_bytes());
        stub[6..9].copy_from_slice(&[0xff, 0x24, 0x25]);
        stub[9..13].copy_from_slice(&self.gate.to_le_bytes());
        stub
    }
}

struct Strings {
    bytes: Vec<u8>,
}

impl Default for Strings {
    fn default() -> Self {
        Self { bytes: vec![0] }
    }
}

impl Strings {
    fn add(&mut self, text: &str) -> usize {
        let at = self.bytes.len();
        self.bytes.extend(text.as_bytes());
        self.bytes.push(0);
        at
    }
}

fn hash_table(symbol_count: usize) -> Vec<u8> {
    let count = symbol_count as u32;
    let first = u32::from(count > 1);
    let chain = (0..count).map(|index| match index {
        0 => 0,
        _ if index + 1 < count => index + 1,
        _ => 0,
    });
    [1, count, first]
        .into_iter()
        .chain(chain)
        .flat_map(u32::to_le_bytes)
        .collect()
}
