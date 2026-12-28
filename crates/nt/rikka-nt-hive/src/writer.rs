use crate::hive::BINS_AT;
use crate::key::{
    BIG_DATA_FROM, DATA_IS_INLINE, NAME_IS_LATIN, VALUE_NAME_IS_LATIN, folded, name_hash,
};
use rikka_encoding::to_utf16_bytes;

const NONE: u32 = u32::MAX;
const BIN_HEADER_LEN: usize = 0x20;
const PAGE_LEN: usize = 0x1000;

/// A key with everything below it, on its way into a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub name: String,
    pub class: Option<String>,
    /// When the key last changed, in 100 ns units since 1601.
    pub written: u64,
    pub values: Vec<TreeValue>,
    pub subkeys: Vec<Self>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeValue {
    pub name: String,
    pub kind: u32,
    pub data: Vec<u8>,
}

fn encoded(name: &str) -> (Vec<u8>, bool) {
    let latin = name.chars().map(u8::try_from).collect::<Result<_, _>>();
    match latin {
        Ok(latin) => (latin, true),
        Err(_) => (to_utf16_bytes(name), false),
    }
}

#[derive(Debug)]
struct Cells {
    bytes: Vec<u8>,
    security: u32,
}

impl Cells {
    fn add(&mut self, contents: &[u8]) -> u32 {
        const ALIGNMENT: usize = 8;
        let offset = self.bytes.len() as u32;
        let len = (4 + contents.len()).next_multiple_of(ALIGNMENT);
        self.bytes.extend((-(len as i32)).to_le_bytes());
        self.bytes.extend(contents);
        self.bytes.resize(offset as usize + len, 0);
        offset
    }

    fn add_numbers(&mut self, numbers: &[u32]) -> u32 {
        let bytes = numbers.iter().flat_map(|number| number.to_le_bytes());
        self.add(&bytes.collect::<Vec<_>>())
    }

    fn set(&mut self, cell: u32, at: usize, number: u32) {
        let at = cell as usize + 4 + at;
        self.bytes[at..at + 4].copy_from_slice(&number.to_le_bytes());
    }

    fn add_data(&mut self, data: &[u8]) -> u32 {
        if data.len() <= BIG_DATA_FROM {
            return self.add(data);
        }
        let parts: Vec<u32> = data
            .chunks(BIG_DATA_FROM)
            .map(|part| self.add(part))
            .collect();
        let list = self.add_numbers(&parts);
        let mut cell = b"db".to_vec();
        cell.extend((parts.len() as u16).to_le_bytes());
        cell.extend(list.to_le_bytes());
        self.add(&cell)
    }

    fn add_value(&mut self, value: &TreeValue) -> u32 {
        let (name, is_latin) = encoded(&value.name);
        let len = value.data.len();
        let (size, data) = if len <= 4 {
            let mut inline = [0; 4];
            inline[..len].copy_from_slice(&value.data);
            (len as u32 | DATA_IS_INLINE, u32::from_le_bytes(inline))
        } else {
            (len as u32, self.add_data(&value.data))
        };
        let mut cell = b"vk".to_vec();
        cell.extend((name.len() as u16).to_le_bytes());
        for number in [size, data, value.kind] {
            cell.extend(number.to_le_bytes());
        }
        let flags = if is_latin { VALUE_NAME_IS_LATIN } else { 0 };
        cell.extend(u32::from(flags).to_le_bytes());
        cell.extend(name);
        self.add(&cell)
    }

    fn add_list(&mut self, keys: &[(u32, u32)]) -> u32 {
        const MOST: usize = 1012;
        let mut leaves = Vec::new();
        for keys in keys.chunks(MOST) {
            let mut leaf = b"lh".to_vec();
            leaf.extend((keys.len() as u16).to_le_bytes());
            for (key, hash) in keys {
                leaf.extend(key.to_le_bytes());
                leaf.extend(hash.to_le_bytes());
            }
            leaves.push(self.add(&leaf));
        }
        if let [leaf] = leaves[..] {
            return leaf;
        }
        let mut list = b"ri".to_vec();
        list.extend((leaves.len() as u16).to_le_bytes());
        list.extend(leaves.iter().flat_map(|leaf| leaf.to_le_bytes()));
        self.add(&list)
    }

    fn add_key(&mut self, tree: &Tree, parent: u32) -> u32 {
        const SUBKEYS_AT: usize = 0x1c;
        const VALUES_AT: usize = 0x28;
        const SECURITY_AT: usize = 0x2c;
        const CLASS_AT: usize = 0x30;
        const IS_ROOT: u16 = 0x4 | 0x8;
        let (name, is_latin) = encoded(&tree.name);
        let class = tree
            .class
            .as_deref()
            .map(to_utf16_bytes)
            .unwrap_or_default();
        let mut flags = if is_latin { NAME_IS_LATIN } else { 0 };
        if parent == NONE {
            flags |= IS_ROOT;
        }
        let longest = |lens: &mut dyn Iterator<Item = usize>| lens.max().unwrap_or_default() as u32;
        let name_len = |name: &str| name.encode_utf16().count() * 2;
        let mut cell = b"nk".to_vec();
        cell.extend(flags.to_le_bytes());
        cell.extend(tree.written.to_le_bytes());
        for number in [
            0,
            parent,
            tree.subkeys.len() as u32,
            0,
            NONE,
            NONE,
            tree.values.len() as u32,
            NONE,
            self.security,
            NONE,
            longest(&mut tree.subkeys.iter().map(|key| name_len(&key.name))),
            longest(
                &mut tree
                    .subkeys
                    .iter()
                    .filter_map(|key| Some(name_len(key.class.as_ref()?))),
            ),
            longest(&mut tree.values.iter().map(|value| name_len(&value.name))),
            longest(&mut tree.values.iter().map(|value| value.data.len())),
            0,
        ] {
            cell.extend(number.to_le_bytes());
        }
        cell.extend((name.len() as u16).to_le_bytes());
        cell.extend((class.len() as u16).to_le_bytes());
        cell.extend(name);
        let key = self.add(&cell);
        if parent == NONE {
            self.security = self.add_security();
            self.set(key, SECURITY_AT, self.security);
        }
        if !class.is_empty() {
            let class = self.add(&class);
            self.set(key, CLASS_AT, class);
        }
        if !tree.values.is_empty() {
            let values: Vec<u32> = tree
                .values
                .iter()
                .map(|value| self.add_value(value))
                .collect();
            let list = self.add_numbers(&values);
            self.set(key, VALUES_AT, list);
        }
        if !tree.subkeys.is_empty() {
            let mut subkeys: Vec<&Tree> = tree.subkeys.iter().collect();
            subkeys.sort_by_cached_key(|key| folded(&key.name));
            let keys: Vec<(u32, u32)> = subkeys
                .into_iter()
                .map(|below| {
                    let hash = name_hash(&folded(&below.name));
                    (self.add_key(below, key), hash)
                })
                .collect();
            let list = self.add_list(&keys);
            self.set(key, SUBKEYS_AT, list);
        }
        key
    }

    fn add_security(&mut self) -> u32 {
        const EVERYBODY: [u8; 20] = [
            1, 0, 4, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let own = self.bytes.len() as u32;
        let mut cell = b"sk\0\0".to_vec();
        for number in [own, own, 1, EVERYBODY.len() as u32] {
            cell.extend(number.to_le_bytes());
        }
        cell.extend(EVERYBODY);
        self.add(&cell)
    }
}

impl Tree {
    /// The file of a hive whose root this key is.
    pub fn to_bytes(&self) -> Vec<u8> {
        const CHECKED_LEN: usize = 0x1fc;
        let mut cells = Cells {
            bytes: vec![0; BIN_HEADER_LEN],
            security: NONE,
        };
        let root = cells.add_key(self, NONE);
        let mut bin = cells.bytes;
        let used = bin.len();
        let len = (used + 8).next_multiple_of(PAGE_LEN);
        bin.extend(((len - used) as u32).to_le_bytes());
        bin.resize(len, 0);
        bin[..4].copy_from_slice(b"hbin");
        bin[8..12].copy_from_slice(&(len as u32).to_le_bytes());

        let mut file = b"regf".to_vec();
        for number in [1_u32, 1] {
            file.extend(number.to_le_bytes());
        }
        file.extend(self.written.to_le_bytes());
        for number in [1_u32, 5, 0, 1, root, len as u32, 1] {
            file.extend(number.to_le_bytes());
        }
        file.resize(CHECKED_LEN, 0);
        let (words, _) = file.as_chunks();
        let sum = words
            .iter()
            .fold(0, |sum, word| sum ^ u32::from_le_bytes(*word));
        file.extend(sum.to_le_bytes());
        file.resize(BINS_AT, 0);
        file.extend(bin);
        file
    }
}
