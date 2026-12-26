use crate::bits::Bits;
use crate::error::Damaged;
use crate::huffman::Decoder;
use crate::matches::repeat;

const SYMBOLS: usize = 512;
const LITERALS: usize = 256;
const LENGTHS_LEN: usize = SYMBOLS / 2;
const SHORTEST_MATCH: usize = 3;
const LONG: usize = 15;
const LONGER: u8 = 255;
const READY: u32 = 16;

pub(crate) fn decompress(
    decoder: &mut Decoder,
    input: &[u8],
    output: &mut [u8],
) -> Result<(), Damaged> {
    let (lengths, input) = input.split_at_checked(LENGTHS_LEN).ok_or(Damaged)?;
    let mut lens = [0; SYMBOLS];
    for (pair, byte) in lens.as_chunks_mut::<2>().0.iter_mut().zip(lengths) {
        *pair = [byte & 0xf, byte >> 4];
    }
    decoder.rebuild(&lens)?;
    let mut bits = Bits::new(input);
    bits.fill(2 * READY);
    let mut at = 0;
    while at < output.len() {
        let symbol = bits.symbol_ready(decoder)?;
        bits.fill(READY);
        let Some(pair) = symbol.checked_sub(LITERALS) else {
            output[at] = symbol as u8;
            at += 1;
            continue;
        };
        let mut len = pair % (LONG + 1);
        if len == LONG {
            let [more] = bits.array()?;
            len = if more == LONGER {
                usize::from(u16::from_le_bytes(bits.array()?))
            } else {
                LONG + usize::from(more)
            };
        }
        len += SHORTEST_MATCH;
        let offset_bits = (pair / (LONG + 1)) as u32;
        let offset = 1 << offset_bits | bits.take_ready(offset_bits) as usize;
        bits.fill(READY);
        repeat(output, at, offset, len)?;
        at += len;
    }
    Ok(())
}
