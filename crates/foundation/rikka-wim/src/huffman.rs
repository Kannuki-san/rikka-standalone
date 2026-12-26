use crate::error::Damaged;

pub(crate) const LONGEST_CODE: usize = 16;

const DIRECT_BITS: usize = 10;
const LEN_BITS: u16 = 4;
const INDIRECT: u16 = 0;

#[derive(Clone, Debug)]
pub(crate) struct Decoder {
    direct: Box<[u16; 1 << DIRECT_BITS]>,
    limits: [u32; LONGEST_CODE + 1],
    first: [(u32, u32); LONGEST_CODE + 1],
    symbols: Vec<u16>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            direct: Box::new([INDIRECT; 1 << DIRECT_BITS]),
            limits: [0; LONGEST_CODE + 1],
            first: [(0, 0); LONGEST_CODE + 1],
            symbols: Vec::new(),
        }
    }
}

impl Decoder {
    pub(crate) fn rebuild(&mut self, lens: &[u8]) -> Result<(), Damaged> {
        let mut counts = [0_u32; LONGEST_CODE + 1];
        for len in lens {
            counts[usize::from(*len)] += 1;
        }
        counts[0] = 0;
        let mut code = 0;
        let mut index = 0;
        let mut next = [0_u32; LONGEST_CODE + 1];
        for len in 1..=LONGEST_CODE {
            code <<= 1;
            self.first[len] = (code, index);
            next[len] = index;
            code += counts[len];
            index += counts[len];
            if code > 1 << len {
                return Err(Damaged);
            }
            self.limits[len] = code << (LONGEST_CODE - len);
        }
        self.symbols.clear();
        self.symbols.resize(index as usize, 0);
        for (symbol, len) in lens.iter().enumerate().filter(|(_, len)| **len != 0) {
            let next = &mut next[usize::from(*len)];
            self.symbols[*next as usize] = symbol as u16;
            *next += 1;
        }
        self.direct.fill(INDIRECT);
        for len in 1..=DIRECT_BITS {
            let (code, index) = self.first[len];
            let span = 1 << (DIRECT_BITS - len);
            for at in 0..counts[len] {
                let symbol = self.symbols[(index + at) as usize];
                let start = (code + at) as usize * span;
                self.direct[start..start + span].fill(symbol << LEN_BITS | len as u16);
            }
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn find(&self, bits: u32) -> Option<(usize, u32)> {
        let entry =
            self.direct[(bits >> (LONGEST_CODE - DIRECT_BITS)) as usize % (1 << DIRECT_BITS)];
        if entry != INDIRECT {
            let len = entry & ((1 << LEN_BITS) - 1);
            return Some((usize::from(entry >> LEN_BITS), len.into()));
        }
        self.find_long(bits)
    }

    #[cold]
    fn find_long(&self, bits: u32) -> Option<(usize, u32)> {
        let len = (1..=LONGEST_CODE).find(|len| bits < self.limits[*len])?;
        let (code, index) = self.first[len];
        let place = index + ((bits >> (LONGEST_CODE - len)).checked_sub(code)?);
        Some((usize::from(*self.symbols.get(place as usize)?), len as u32))
    }
}
