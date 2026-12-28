use crate::error::Damaged;
use crate::huffman::{Decoder, LONGEST_CODE};

const WORD: usize = 2;
const WORD_BITS: u32 = 16;

#[derive(Debug)]
pub(crate) struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    ahead: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(input: &'a [u8]) -> Self {
        Self {
            input,
            at: 0,
            ahead: 0,
            count: 0,
        }
    }

    #[inline(always)]
    fn word(&self) -> u64 {
        match self.input.get(self.at..self.at + WORD) {
            Some(word) => u16::from_le_bytes([word[0], word[1]]).into(),
            None => 0,
        }
    }

    #[inline(always)]
    pub(crate) fn fill(&mut self, wanted: u32) {
        while self.count < wanted {
            self.ahead |= self.word() << (u64::BITS - WORD_BITS - self.count);
            self.at += WORD;
            self.count += WORD_BITS;
        }
    }

    #[inline(always)]
    pub(crate) fn take_ready(&mut self, count: u32) -> u32 {
        let bits = (self.ahead >> 1 >> (u64::BITS - 1 - count)) as u32;
        self.ahead <<= count;
        self.count -= count;
        bits
    }

    #[inline(always)]
    pub(crate) fn take(&mut self, count: u32) -> u32 {
        self.fill(count);
        self.take_ready(count)
    }

    #[inline(always)]
    pub(crate) fn symbol_ready(&mut self, decoder: &Decoder) -> Result<usize, Damaged> {
        let bits = (self.ahead >> (u64::BITS - LONGEST_CODE as u32)) as u32;
        let (symbol, len) = decoder.find(bits).ok_or(Damaged)?;
        self.ahead <<= len;
        self.count -= len;
        Ok(symbol)
    }

    #[inline(always)]
    pub(crate) fn symbol(&mut self, decoder: &Decoder) -> Result<usize, Damaged> {
        self.fill(LONGEST_CODE as u32);
        self.symbol_ready(decoder)
    }

    pub(crate) fn align(&mut self) {
        self.fill(1);
        let unread = (self.count - 1) / WORD_BITS;
        self.at -= unread as usize * WORD;
        self.ahead = 0;
        self.count = 0;
    }

    pub(crate) fn bytes(&mut self, len: usize) -> Result<&'a [u8], Damaged> {
        let end = self.at.checked_add(len).ok_or(Damaged)?;
        let bytes = self.input.get(self.at..end).ok_or(Damaged)?;
        self.at = end;
        Ok(bytes)
    }

    pub(crate) fn array<const LEN: usize>(&mut self) -> Result<[u8; LEN], Damaged> {
        self.bytes(LEN)?.try_into().map_err(|_| Damaged)
    }
}
