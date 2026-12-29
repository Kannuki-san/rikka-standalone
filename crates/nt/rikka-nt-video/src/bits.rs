#[derive(Clone, Copy, Debug)]
pub(crate) struct Flags {
    word: u32,
    at: u32,
}

impl Flags {
    pub(crate) fn new(word: impl Into<u32>) -> Self {
        Self {
            word: word.into(),
            at: 0,
        }
    }

    pub(crate) fn next(&mut self) -> bool {
        self.take(1) != 0
    }

    pub(crate) fn take(&mut self, len: u32) -> u32 {
        let value = self.word >> self.at & ((1 << len) - 1);
        self.at += len;
        value
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Header<'a> {
    bytes: &'a [u8],
    at: usize,
    is_escaped: bool,
    zeros: u32,
    current: u8,
    left: u32,
}

impl<'a> Header<'a> {
    pub(crate) fn new(bytes: &'a [u8], is_escaped: bool) -> Self {
        Self {
            bytes,
            at: 0,
            is_escaped,
            zeros: 0,
            current: 0,
            left: 0,
        }
    }

    fn fill(&mut self) -> Option<()> {
        const ESCAPE: u8 = 3;
        let mut byte = *self.bytes.get(self.at)?;
        if self.is_escaped && self.zeros >= 2 && byte == ESCAPE {
            self.at += 1;
            self.zeros = 0;
            byte = *self.bytes.get(self.at)?;
        }
        self.at += 1;
        self.zeros = if byte == 0 { self.zeros + 1 } else { 0 };
        self.current = byte;
        self.left = 8;
        Some(())
    }

    pub(crate) fn bit(&mut self) -> Option<u32> {
        if self.left == 0 {
            self.fill()?;
        }
        self.left -= 1;
        Some(u32::from(self.current >> self.left & 1))
    }

    pub(crate) fn take(&mut self, len: u32) -> Option<u32> {
        (0..len).try_fold(0, |value, _| Some(value << 1 | self.bit()?))
    }

    pub(crate) fn exponential(&mut self) -> Option<u32> {
        const LONGEST: u32 = 31;
        let mut len = 0;
        while self.bit()? == 0 {
            len += 1;
            if len > LONGEST {
                return None;
            }
        }
        Some((1 << len) - 1 + self.take(len)?)
    }
}
