use crate::error::Damaged;

const WORD: usize = 2;
const WORD_BITS: u32 = 16;
const PROBABILITY_BITS: u32 = 6;
const CERTAIN: u32 = 1 << PROBABILITY_BITS;

#[derive(Clone, Copy, Debug)]
struct Probability {
    zeros: u32,
    recent: u64,
}

impl Probability {
    const FIRST: Self = Self {
        zeros: 48,
        recent: 0x5555_5555,
    };

    #[inline(always)]
    fn follow(&mut self, bit: bool) {
        self.zeros = self.zeros + (self.recent >> 63) as u32 - u32::from(bit);
        self.recent = self.recent << 1 | u64::from(bit);
    }
}

#[derive(Debug)]
pub(super) struct Choice<const STATES: usize> {
    state: usize,
    probabilities: [Probability; STATES],
}

impl<const STATES: usize> Choice<STATES> {
    pub(super) fn new() -> Self {
        Self {
            state: 0,
            probabilities: [Probability::FIRST; STATES],
        }
    }
}

#[derive(Debug)]
pub(super) struct RangeDecoder<'a> {
    range: u32,
    code: u32,
    words: std::slice::Iter<'a, [u8; WORD]>,
}

impl<'a> RangeDecoder<'a> {
    pub(super) fn new(input: &'a [u8]) -> Result<Self, Damaged> {
        let mut words = input.as_chunks::<WORD>().0.iter();
        let mut word = || {
            words
                .next()
                .map(|word| u32::from(u16::from_le_bytes(*word)))
        };
        let code = word().ok_or(Damaged)? << WORD_BITS | word().ok_or(Damaged)?;
        Ok(Self {
            range: u32::MAX,
            code,
            words,
        })
    }

    #[inline(always)]
    pub(super) fn read<const STATES: usize>(&mut self, choice: &mut Choice<STATES>) -> bool {
        let probability = &mut choice.probabilities[choice.state % STATES];
        if self.range >> WORD_BITS == 0 {
            self.range <<= WORD_BITS;
            let word = self
                .words
                .next()
                .map_or(0, |word| u16::from_le_bytes(*word));
            self.code = self.code << WORD_BITS | u32::from(word);
        }
        let zeros = probability.zeros.clamp(1, CERTAIN - 1);
        let bound = (self.range >> PROBABILITY_BITS) * zeros;
        let bit = self.code >= bound;
        if bit {
            self.range -= bound;
            self.code -= bound;
        } else {
            self.range = bound;
        }
        probability.follow(bit);
        choice.state = (choice.state << 1 | usize::from(bit)) % STATES;
        bit
    }
}
