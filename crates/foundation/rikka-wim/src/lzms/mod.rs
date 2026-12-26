mod adaptive;
mod calls;
mod range;
mod slots;

use self::adaptive::{BackwardBits, Codes};
use self::calls::Calls;
use self::range::{Choice, RangeDecoder};
use self::slots::{Slots, lengths, offsets};
use crate::error::Damaged;
use crate::matches::repeat;

const RECENT: usize = 3;
const LITERALS: usize = 256;
const LENGTHS: usize = 54;
const POWERS: usize = 8;
const REBUILT_OFTEN: u32 = 512;
const REBUILT_SELDOM: u32 = 1024;
const MAIN_STATES: usize = 16;
const MATCH_STATES: usize = 32;
const PLACE_STATES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Previous {
    Literal,
    Match,
    Difference,
}

#[derive(Debug)]
struct Recent<T>([T; RECENT + 1]);

impl<T: Copy> Recent<T> {
    fn push(&mut self, place: T) {
        self.0.copy_within(..RECENT, 1);
        self.0[0] = place;
    }

    fn take(&mut self, index: usize, skips: bool) -> T {
        let at = index + usize::from(skips);
        let place = self.0[at];
        self.0[at] = self.0[index];
        self.0.copy_within(..index, 1);
        self.0[0] = place;
        place
    }
}

#[derive(Debug)]
struct Source {
    is_recent: Choice<PLACE_STATES>,
    is_later: [Choice<PLACE_STATES>; RECENT - 1],
}

impl Source {
    fn new() -> Self {
        Self {
            is_recent: Choice::new(),
            is_later: std::array::from_fn(|_| Choice::new()),
        }
    }

    #[inline(always)]
    fn read(&mut self, range: &mut RangeDecoder<'_>) -> Option<usize> {
        if !range.read(&mut self.is_recent) {
            return None;
        }
        let mut later = self.is_later.iter_mut();
        Some(
            later
                .position(|is_later| !range.read(is_later))
                .unwrap_or(RECENT - 1),
        )
    }
}

#[inline(always)]
fn number(bits: &mut BackwardBits<'_>, codes: &mut Codes, slots: &[Slots]) -> Result<u32, Damaged> {
    let Slots { base, extra } = slots[codes.read(bits)?];
    Ok(base + bits.take(extra))
}

#[derive(Debug, Default)]
pub(crate) struct Lzms {
    calls: Calls,
}

impl Lzms {
    pub(crate) fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<(), Damaged> {
        unpack(input, output)?;
        self.calls.make_relative(output);
        Ok(())
    }
}

fn unpack(input: &[u8], output: &mut [u8]) -> Result<(), Damaged> {
    let mut range = RangeDecoder::new(input)?;
    let mut bits = BackwardBits::new(input);
    let offsets = offsets();
    let lengths = lengths();
    let reachable = output.len().saturating_sub(1) as u32;
    let offset_count = offsets
        .partition_point(|slot| slot.base <= reachable)
        .max(1);
    let mut literal_codes = Codes::new(LITERALS, REBUILT_SELDOM)?;
    let mut offset_codes = Codes::new(offset_count, REBUILT_SELDOM)?;
    let mut length_codes = Codes::new(LENGTHS, REBUILT_OFTEN)?;
    let mut difference_codes = Codes::new(offset_count, REBUILT_SELDOM)?;
    let mut power_codes = Codes::new(POWERS, REBUILT_OFTEN)?;
    let mut is_match = Choice::<MAIN_STATES>::new();
    let mut is_difference = Choice::<MATCH_STATES>::new();
    let mut match_source = Source::new();
    let mut difference_source = Source::new();
    let mut recent = Recent([1, 2, 3, 4]);
    let mut recent_differences = Recent([(0, 1), (0, 2), (0, 3), (0, 4)]);
    let mut previous = Previous::Literal;
    let mut at = 0;
    while at < output.len() {
        if !range.read(&mut is_match) {
            output[at] = literal_codes.read(&mut bits)? as u8;
            at += 1;
            previous = Previous::Literal;
        } else if !range.read(&mut is_difference) {
            let offset = match match_source.read(&mut range) {
                Some(index) => recent.take(index, previous == Previous::Match),
                None => {
                    let offset = number(&mut bits, &mut offset_codes, offsets)?;
                    recent.push(offset);
                    offset
                }
            };
            let len = number(&mut bits, &mut length_codes, lengths)? as usize;
            repeat(output, at, offset as usize, len)?;
            at += len;
            previous = Previous::Match;
        } else {
            let (power, offset) = match difference_source.read(&mut range) {
                Some(index) => recent_differences.take(index, previous == Previous::Difference),
                None => {
                    let power = power_codes.read(&mut bits)? as u32;
                    let offset = number(&mut bits, &mut difference_codes, offsets)?;
                    recent_differences.push((power, offset));
                    (power, offset)
                }
            };
            let len = number(&mut bits, &mut length_codes, lengths)? as usize;
            repeat_differences(output, at, (offset as usize) << power, 1 << power, len)?;
            at += len;
            previous = Previous::Difference;
        }
    }
    Ok(())
}

fn repeat_differences(
    output: &mut [u8],
    at: usize,
    offset: usize,
    span: usize,
    len: usize,
) -> Result<(), Damaged> {
    if offset + span > at || len > output.len() - at {
        return Err(Damaged);
    }
    for at in at..at + len {
        let difference = output[at - offset].wrapping_sub(output[at - offset - span]);
        output[at] = output[at - span].wrapping_add(difference);
    }
    Ok(())
}
