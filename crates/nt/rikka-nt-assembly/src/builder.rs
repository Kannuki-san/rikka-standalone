const STRING_SECTION_MAGIC: u32 = 0x6448_7353;
const STRING_HEADER_LEN: usize = 0x2c;
const STRING_ENTRY_LEN: usize = 0x18;
const HASH_X65599: u32 = 1;
const IGNORES_CASE: u32 = 1;
const IS_SORTED: u32 = 2;

#[derive(Debug, Default)]
pub(crate) struct Bytes(pub(crate) Vec<u8>);

impl Bytes {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn align(&mut self) -> usize {
        self.0.resize(self.0.len().next_multiple_of(8), 0);
        self.0.len()
    }

    pub(crate) fn reserve(&mut self, len: usize) -> usize {
        let at = self.align();
        self.0.resize(at + len, 0);
        at
    }

    pub(crate) fn put(&mut self, at: usize, value: u32) {
        self.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn put_all(&mut self, at: usize, values: &[u32]) {
        for (index, value) in values.iter().enumerate() {
            self.put(at + index * 4, *value);
        }
    }

    pub(crate) fn text(&mut self, text: &str) -> (u32, u32) {
        let at = self.align();
        for unit in text.encode_utf16().chain([0]) {
            self.0.extend(unit.to_le_bytes());
        }
        ((self.0.len() - at - 2) as u32, at as u32)
    }
}

pub(crate) fn hash(name: &str) -> u32 {
    name.chars()
        .map(|letter| {
            let mut upper = letter.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(upper), None) => upper,
                _ => letter,
            }
        })
        .collect::<String>()
        .encode_utf16()
        .fold(0u32, |hash, unit| {
            hash.wrapping_mul(65599).wrapping_add(unit.into())
        })
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) key: String,
    pub(crate) assembly: u32,
}

pub(crate) fn string_section(
    entries: &[Entry],
    mut data: impl FnMut(&mut Bytes, usize) -> usize,
) -> Bytes {
    let mut section = Bytes::default();
    let header = section.reserve(STRING_HEADER_LEN);
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&index| hash(&entries[index].key));
    let list = section.reserve(entries.len() * STRING_ENTRY_LEN);
    for (place, &index) in order.iter().enumerate() {
        let entry = &entries[index];
        let (key_len, key_at) = section.text(&entry.key);
        let start = data(&mut section, index);
        let len = section.len() - start;
        section.put_all(
            list + place * STRING_ENTRY_LEN,
            &[
                hash(&entry.key),
                key_at,
                key_len,
                start as u32,
                len as u32,
                entry.assembly,
            ],
        );
    }
    section.put_all(
        header,
        &[
            STRING_SECTION_MAGIC,
            STRING_HEADER_LEN as u32,
            1,
            1,
            IGNORES_CASE | IS_SORTED,
            entries.len() as u32,
            list as u32,
            HASH_X65599,
        ],
    );
    section
}
