use crate::error::Damaged;
use crate::huffman::{Decoder, LONGEST_CODE};

const WORD: usize = 2;
const WORD_BITS: u32 = 16;
const LONGEST: usize = 15;

#[derive(Debug)]
pub(super) struct BackwardBits<'a> {
    words: std::iter::Rev<std::slice::Iter<'a, [u8; WORD]>>,
    ahead: u64,
    count: u32,
}

impl<'a> BackwardBits<'a> {
    pub(super) fn new(input: &'a [u8]) -> Self {
        Self {
            words: input.as_chunks::<WORD>().0.iter().rev(),
            ahead: 0,
            count: 0,
        }
    }

    #[inline(always)]
    fn fill(&mut self, wanted: u32) {
        while self.count < wanted {
            let word = self
                .words
                .next()
                .map_or(0, |word| u16::from_le_bytes(*word));
            self.ahead |= u64::from(word) << (u64::BITS - WORD_BITS - self.count);
            self.count += WORD_BITS;
        }
    }

    #[inline(always)]
    fn skip(&mut self, count: u32) {
        self.ahead <<= count;
        self.count -= count;
    }

    #[inline(always)]
    pub(super) fn take(&mut self, count: u32) -> u32 {
        self.fill(count);
        let bits = (self.ahead >> 1 >> (u64::BITS - 1 - count)) as u32;
        self.skip(count);
        bits
    }
}

#[derive(Debug)]
pub(super) struct Codes {
    decoder: Decoder,
    frequencies: Vec<u32>,
    lens: Vec<u8>,
    rebuilt_every: u32,
    left: u32,
    tree: Tree,
}

impl Codes {
    pub(super) fn new(symbols: usize, rebuilt_every: u32) -> Result<Self, Damaged> {
        let mut codes = Self {
            decoder: Decoder::default(),
            frequencies: vec![1; symbols],
            lens: vec![0; symbols],
            rebuilt_every,
            left: rebuilt_every,
            tree: Tree::default(),
        };
        codes.rebuild()?;
        Ok(codes)
    }

    fn rebuild(&mut self) -> Result<(), Damaged> {
        self.tree.assign(&self.frequencies, &mut self.lens);
        self.decoder.rebuild(&self.lens)
    }

    #[inline(always)]
    pub(super) fn read(&mut self, bits: &mut BackwardBits<'_>) -> Result<usize, Damaged> {
        bits.fill(LONGEST_CODE as u32);
        let ahead = (bits.ahead >> (u64::BITS - LONGEST_CODE as u32)) as u32;
        let (symbol, len) = self.decoder.find(ahead).ok_or(Damaged)?;
        bits.skip(len);
        self.frequencies[symbol] += 1;
        self.left -= 1;
        if self.left == 0 {
            self.start_anew()?;
        }
        Ok(symbol)
    }

    #[cold]
    fn start_anew(&mut self) -> Result<(), Damaged> {
        self.rebuild()?;
        for frequency in &mut self.frequencies {
            *frequency = *frequency / 2 + 1;
        }
        self.left = self.rebuilt_every;
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Tree {
    leaves: Vec<(u32, u16)>,
    inner: Vec<u32>,
    parents: Vec<usize>,
    depths: Vec<usize>,
}

impl Tree {
    fn assign(&mut self, frequencies: &[u32], lens: &mut [u8]) {
        self.leaves.clear();
        self.leaves.extend(
            (0..)
                .zip(frequencies)
                .map(|(symbol, frequency)| (*frequency, symbol)),
        );
        self.leaves.sort_unstable();
        let counts = match self.leaves.len() {
            0 => return,
            1 | 2 => {
                let mut counts = [0; LONGEST + 1];
                counts[1] = self.leaves.len();
                counts
            }
            _ => {
                self.join();
                self.count_lens()
            }
        };
        let mut leaves = self.leaves.iter();
        for (len, count) in counts.into_iter().enumerate().rev() {
            for (_, symbol) in leaves.by_ref().take(count) {
                lens[usize::from(*symbol)] = len as u8;
            }
        }
    }

    fn join(&mut self) {
        self.inner.clear();
        self.parents.clear();
        self.parents.resize(self.leaves.len(), 0);
        let (mut leaf, mut node) = (0, 0);
        for made in 0..self.leaves.len() - 1 {
            let mut frequency = 0;
            for _ in 0..2 {
                let rarest = self.leaves.get(leaf).map(|(frequency, _)| *frequency);
                match (rarest, self.inner.get(node)) {
                    (Some(rare), inner) if inner.is_none_or(|inner| rare <= *inner) => {
                        frequency += rare;
                        leaf += 1;
                    }
                    (_, inner) => {
                        frequency += inner.copied().unwrap_or_default();
                        self.parents[node] = made;
                        node += 1;
                    }
                }
            }
            self.inner.push(frequency);
        }
    }

    fn count_lens(&mut self) -> [usize; LONGEST + 1] {
        let mut counts = [0; LONGEST + 1];
        counts[1] = 2;
        let root = self.inner.len() - 1;
        self.depths.clear();
        self.depths.resize(root + 1, 0);
        for node in (0..root).rev() {
            let depth = self.depths[self.parents[node]] + 1;
            self.depths[node] = depth;
            let mut len = depth;
            if len >= LONGEST {
                len = LONGEST - 1;
                while counts[len] == 0 {
                    len -= 1;
                }
            }
            counts[len] -= 1;
            counts[len + 1] += 2;
        }
        counts
    }
}
