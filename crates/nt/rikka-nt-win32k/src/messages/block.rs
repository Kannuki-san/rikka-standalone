const WORD: usize = size_of::<u64>();

#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub(crate) callback: u32,
    pub(crate) bytes: Vec<u8>,
    pointers: Vec<(usize, usize)>,
}

impl Block {
    pub(crate) fn new(callback: u32) -> Self {
        Self {
            callback,
            bytes: Vec::new(),
            pointers: Vec::new(),
        }
    }

    pub(crate) fn captured(callback: u32) -> Self {
        const CAPTURE_LEN: usize = 0x28;
        let mut block = Self::new(callback);
        block.bytes.resize(CAPTURE_LEN, 0);
        block
    }

    pub(crate) fn words(mut self, words: &[u64]) -> Self {
        for word in words {
            self.bytes.extend(word.to_le_bytes());
        }
        self
    }

    pub(crate) fn raw(mut self, bytes: &[u8]) -> Self {
        self.bytes.extend(bytes);
        self.bytes
            .resize(self.bytes.len().next_multiple_of(WORD), 0);
        self
    }

    pub(crate) fn behind(mut self, field: usize, bytes: &[u8]) -> Self {
        self.pointers.push((field, self.bytes.len()));
        self.raw(bytes)
    }

    pub(crate) fn at(mut self, address: u64) -> Vec<u8> {
        for (field, place) in self.pointers {
            let place = address + place as u64;
            self.bytes[field..field + WORD].copy_from_slice(&place.to_le_bytes());
        }
        self.bytes
    }
}
