use crate::bits::Bits;
use crate::error::Damaged;
use crate::huffman::Decoder;
use crate::matches::repeat;

const LITERALS: usize = 256;
const LENGTHS_PER_SLOT: usize = 8;
const LENGTH_SYMBOLS: usize = 249;
const ALIGNED_SYMBOLS: usize = 8;
const ALIGNED_BITS: u32 = 3;
const PRE_SYMBOLS: usize = 20;
const MOST_SLOTS: usize = 50;
const MOST_MAIN_SYMBOLS: usize = LITERALS + MOST_SLOTS * LENGTHS_PER_SLOT;
const SHORTEST_MATCH: usize = 2;
const RECENT: usize = 3;
const OFFSET_ADJUSTMENT: usize = 2;
const USUAL_BLOCK: usize = 0x8000;
const MATCH_BITS: u32 = 48;
const SMALLEST_WINDOW_BITS: u32 = 15;
const LARGEST_WINDOW_BITS: u32 = 21;

const SLOTS: [usize; 7] = [30, 32, 34, 36, 38, 42, 50];

const fn extra_bits(slot: usize) -> u32 {
    const MOST: u32 = 17;
    if slot < 4 {
        return 0;
    }
    let bits = (slot / 2 - 1) as u32;
    if bits < MOST { bits } else { MOST }
}

const OFFSETS: [(u32, u32); MOST_SLOTS] = {
    let mut offsets = [(0, 0); MOST_SLOTS];
    let mut slot = 0;
    let mut base = 0;
    while slot < MOST_SLOTS {
        offsets[slot] = (base, extra_bits(slot));
        base += 1 << extra_bits(slot);
        slot += 1;
    }
    offsets
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Verbatim,
    Aligned,
    Uncompressed,
}

#[derive(Debug)]
pub(crate) struct Lzx {
    window_bits: u32,
    main_lens: [u8; MOST_MAIN_SYMBOLS],
    length_lens: [u8; LENGTH_SYMBOLS],
    main: Decoder,
    length: Decoder,
    aligned: Decoder,
    pre: Decoder,
}

impl Lzx {
    pub(crate) fn new(chunk_size: usize) -> Option<Self> {
        let window_bits = chunk_size
            .next_power_of_two()
            .trailing_zeros()
            .max(SMALLEST_WINDOW_BITS);
        (window_bits <= LARGEST_WINDOW_BITS).then(|| Self {
            window_bits,
            main_lens: [0; MOST_MAIN_SYMBOLS],
            length_lens: [0; LENGTH_SYMBOLS],
            main: Decoder::default(),
            length: Decoder::default(),
            aligned: Decoder::default(),
            pre: Decoder::default(),
        })
    }

    pub(crate) fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<(), Damaged> {
        self.main_lens.fill(0);
        self.length_lens.fill(0);
        let mut bits = Bits::new(input);
        let mut recent = [1; RECENT];
        let mut at = 0;
        while at < output.len() {
            let (block, len) = self.read_header(&mut bits)?;
            let end = at.checked_add(len).filter(|end| *end <= output.len());
            let end = end.ok_or(Damaged)?;
            if block == Block::Uncompressed {
                bits.align();
                for offset in &mut recent {
                    *offset = u32::from_le_bytes(bits.array()?) as usize;
                }
                output[at..end].copy_from_slice(bits.bytes(len)?);
                if len % 2 == 1 && end < output.len() {
                    bits.bytes(1)?;
                }
            } else {
                self.read_codes(&mut bits, block)?;
                self.unpack(&mut bits, block, &mut recent, &mut output[..end], at)?;
            }
            at = end;
        }
        translate_calls(output);
        Ok(())
    }

    fn read_header(&self, bits: &mut Bits<'_>) -> Result<(Block, usize), Damaged> {
        let block = match bits.take(3) {
            1 => Block::Verbatim,
            2 => Block::Aligned,
            3 => Block::Uncompressed,
            _ => return Err(Damaged),
        };
        let len = if bits.take(1) == 1 {
            USUAL_BLOCK
        } else if self.window_bits > SMALLEST_WINDOW_BITS {
            (bits.take(16) << 8 | bits.take(8)) as usize
        } else {
            bits.take(16) as usize
        };
        if len == 0 {
            return Err(Damaged);
        }
        Ok((block, len))
    }

    fn read_codes(&mut self, bits: &mut Bits<'_>, block: Block) -> Result<(), Damaged> {
        if block == Block::Aligned {
            let lens: [u8; ALIGNED_SYMBOLS] = std::array::from_fn(|_| bits.take(3) as u8);
            self.aligned.rebuild(&lens)?;
        }
        let slots = SLOTS[(self.window_bits - SMALLEST_WINDOW_BITS) as usize];
        let main_symbols = LITERALS + slots * LENGTHS_PER_SLOT;
        let (literals, matches) = self.main_lens[..main_symbols].split_at_mut(LITERALS);
        for lens in [literals, matches] {
            read_lens(bits, &mut self.pre, lens)?;
        }
        self.main.rebuild(&self.main_lens[..main_symbols])?;
        read_lens(bits, &mut self.pre, &mut self.length_lens)?;
        self.length.rebuild(&self.length_lens)
    }

    fn unpack(
        &self,
        bits: &mut Bits<'_>,
        block: Block,
        recent: &mut [usize; RECENT],
        output: &mut [u8],
        mut at: usize,
    ) -> Result<(), Damaged> {
        while at < output.len() {
            bits.fill(MATCH_BITS);
            let symbol = bits.symbol_ready(&self.main)?;
            let Some(pair) = symbol.checked_sub(LITERALS) else {
                output[at] = symbol as u8;
                at += 1;
                continue;
            };
            let mut len = pair % LENGTHS_PER_SLOT + SHORTEST_MATCH;
            if pair % LENGTHS_PER_SLOT == LENGTHS_PER_SLOT - 1 {
                len += bits.symbol_ready(&self.length)?;
            }
            let slot = pair / LENGTHS_PER_SLOT;
            let offset = if slot < RECENT {
                let offset = recent[slot];
                recent[slot] = recent[0];
                offset
            } else {
                let (base, extra) = OFFSETS[slot];
                let within = if block == Block::Aligned && extra >= ALIGNED_BITS {
                    let high = bits.take(extra - ALIGNED_BITS) as usize;
                    high << ALIGNED_BITS | bits.symbol(&self.aligned)?
                } else {
                    bits.take(extra) as usize
                };
                recent[2] = recent[1];
                recent[1] = recent[0];
                (base as usize + within).wrapping_sub(OFFSET_ADJUSTMENT)
            };
            recent[0] = offset;
            repeat(output, at, offset, len)?;
            at += len;
        }
        Ok(())
    }
}

fn read_lens(bits: &mut Bits<'_>, pre: &mut Decoder, lens: &mut [u8]) -> Result<(), Damaged> {
    const ZEROS: usize = 17;
    const MANY_ZEROS: usize = 18;
    const SAME: usize = 19;
    const LENGTHS: u8 = 17;
    let pre_lens: [u8; PRE_SYMBOLS] = std::array::from_fn(|_| bits.take(4) as u8);
    pre.rebuild(&pre_lens)?;
    let changed = |len: u8, by: usize| (len + LENGTHS - by as u8) % LENGTHS;
    let mut at = 0;
    while at < lens.len() {
        let symbol = bits.symbol(pre)?;
        let (count, len) = match symbol {
            ZEROS => (4 + bits.take(4) as usize, 0),
            MANY_ZEROS => (20 + bits.take(5) as usize, 0),
            SAME => {
                let count = 4 + bits.take(1) as usize;
                let by = bits.symbol(pre)?;
                if by >= ZEROS {
                    return Err(Damaged);
                }
                (count, changed(lens[at], by))
            }
            by => (1, changed(lens[at], by)),
        };
        let end = (at + count).min(lens.len());
        lens[at..end].fill(len);
        at = end;
    }
    Ok(())
}

fn translate_calls(output: &mut [u8]) {
    const CALL: u8 = 0xe8;
    const CALL_LEN: usize = 5;
    const UNTOUCHED: usize = 10;
    const FILE_LEN: i32 = 12_000_000;
    let end = output.len().saturating_sub(UNTOUCHED);
    let mut at = 0;
    while at < end {
        if output[at] != CALL {
            at += 1;
            continue;
        }
        let target = &mut output[at + 1..at + CALL_LEN];
        let absolute = i32::from_le_bytes([target[0], target[1], target[2], target[3]]);
        let position = at as i32;
        let relative = match absolute {
            0..FILE_LEN => Some(absolute - position),
            _ if absolute < 0 && absolute >= -position => Some(absolute + FILE_LEN),
            _ => None,
        };
        if let Some(relative) = relative {
            target.copy_from_slice(&relative.to_le_bytes());
        }
        at += CALL_LEN;
    }
}
