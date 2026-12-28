pub(super) const NONE: u64 = u64::MAX;

#[derive(Debug, Default)]
pub(super) struct Packed(Vec<u8>);

impl Packed {
    pub(super) fn reserve(&mut self, len: usize) -> usize {
        let at = self.0.len().next_multiple_of(8);
        self.0.resize(at + len, 0);
        at
    }

    pub(super) fn put(&mut self, at: usize, value: u64) {
        self.0[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    pub(super) fn text(&mut self, text: &str) -> u64 {
        let at = self.reserve(0);
        self.0
            .extend(crate::text::to_utf16_bytes(&format!("{text}\0")));
        at as u64
    }

    pub(super) fn list<T>(
        &mut self,
        at: usize,
        things: &[T],
        mut add: impl FnMut(&mut Self, &T) -> u64,
    ) {
        let array = self.reserve(things.len() * 8);
        self.put(at, things.len() as u64);
        let is_empty = things.is_empty();
        self.put(at + 8, if is_empty { NONE } else { array as u64 });
        for (index, thing) in things.iter().enumerate() {
            let place = add(self, thing);
            self.put(array + index * 8, place);
        }
    }

    pub(super) fn into_bytes(mut self) -> Vec<u8> {
        self.reserve(0);
        self.0
    }
}

pub(super) fn texts(texts: &[String]) -> Vec<u8> {
    const LEN: usize = 0x10;
    let mut packed = Packed::default();
    let at = packed.reserve(LEN);
    packed.list(at, texts, |packed, text| packed.text(text));
    packed.into_bytes()
}
