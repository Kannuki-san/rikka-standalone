const STEPS: u32 = 8;
const STEP_BITS: u32 = STEPS.ilog2();
const CLASSES: usize = ((u64::BITS - STEP_BITS + 1) * STEPS) as usize;
const WORDS: usize = CLASSES.div_ceil(u64::BITS as usize);
const NONE: u32 = u32::MAX;

/// A range taken out of [`Ranges`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub offset: u64,
    pub len: u64,
    pub(crate) slot: u32,
}

#[derive(Clone, Copy, Debug)]
struct Chunk {
    offset: u64,
    len: u64,
    before: u32,
    behind: u32,
    previous: u32,
    next: u32,
    is_free: bool,
}

/// Divides a length into ranges and joins what is given back.
///
/// Free chunks are kept in lists by their length, eight for each power of two,
/// and a map of bits tells which lists hold any. A range comes from the first
/// list whose chunks may fit, so it is close to the best fit without a search
/// through all of them.
#[derive(Clone, Debug)]
pub struct Ranges {
    len: u64,
    taken: u64,
    chunks: Vec<Chunk>,
    unused: Vec<u32>,
    heads: [u32; CLASSES],
    filled: [u64; WORDS],
}

fn class_of(len: u64) -> usize {
    if len < u64::from(STEPS) {
        return len as usize;
    }
    let power = len.ilog2();
    let step = (len >> (power - STEP_BITS)) as u32 & (STEPS - 1);
    ((power - STEP_BITS + 1) * STEPS + step) as usize
}

impl Ranges {
    #[must_use]
    pub fn new(len: u64) -> Self {
        let mut ranges = Self {
            len,
            taken: 0,
            chunks: Vec::new(),
            unused: Vec::new(),
            heads: [NONE; CLASSES],
            filled: [0; WORDS],
        };
        if len > 0 {
            let whole = ranges.add(Chunk {
                offset: 0,
                len,
                before: NONE,
                behind: NONE,
                previous: NONE,
                next: NONE,
                is_free: true,
            });
            ranges.link(whole);
        }
        ranges
    }

    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// How much of the length is taken.
    #[must_use]
    pub const fn taken(&self) -> u64 {
        self.taken
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.taken == 0
    }

    /// A range of `len` that starts at a multiple of `alignment`, which is a
    /// power of two.
    pub fn take(&mut self, len: u64, alignment: u64) -> Option<Range> {
        let len = len.max(1);
        if len > self.len - self.taken {
            return None;
        }
        let mut class = self.filled_from(class_of(len));
        while let Some(found) = class {
            let mut slot = self.heads[found];
            while slot != NONE {
                let chunk = self.chunks[slot as usize];
                let start = chunk.offset.next_multiple_of(alignment);
                if start + len <= chunk.offset + chunk.len {
                    return Some(self.carve(slot, start, len));
                }
                slot = chunk.next;
            }
            class = self.filled_from(found + 1);
        }
        None
    }

    /// Gives back a range that was taken from here.
    pub fn give_back(&mut self, range: Range) {
        let slot = range.slot;
        let chunk = self.chunks[slot as usize];
        assert!(
            !chunk.is_free && chunk.offset == range.offset && chunk.len == range.len,
            "a range is given back once, to where it was taken from"
        );
        self.taken -= range.len;
        let mut whole = slot;
        if let Some(before) = self.free_neighbour(chunk.before) {
            self.unlink(before);
            self.join(before, slot);
            whole = before;
        }
        if let Some(behind) = self.free_neighbour(self.chunks[whole as usize].behind) {
            self.unlink(behind);
            self.join(whole, behind);
        }
        self.link(whole);
    }

    fn free_neighbour(&self, slot: u32) -> Option<u32> {
        let chunk = self.chunks.get(slot as usize)?;
        chunk.is_free.then_some(slot)
    }

    fn carve(&mut self, slot: u32, start: u64, len: u64) -> Range {
        self.unlink(slot);
        let gap = start - self.chunks[slot as usize].offset;
        let slot = match gap {
            0 => slot,
            gap => {
                let rest = self.split(slot, gap);
                self.link(slot);
                rest
            }
        };
        if self.chunks[slot as usize].len > len {
            let rest = self.split(slot, len);
            self.link(rest);
        }
        self.chunks[slot as usize].is_free = false;
        self.taken += len;
        Range {
            offset: start,
            len,
            slot,
        }
    }

    /// Cuts a chunk behind `len` and answers the slot of what is behind.
    fn split(&mut self, slot: u32, len: u64) -> u32 {
        let chunk = self.chunks[slot as usize];
        let rest = self.add(Chunk {
            offset: chunk.offset + len,
            len: chunk.len - len,
            before: slot,
            behind: chunk.behind,
            previous: NONE,
            next: NONE,
            is_free: true,
        });
        if let Some(behind) = self.chunks.get_mut(chunk.behind as usize) {
            behind.before = rest;
        }
        let chunk = &mut self.chunks[slot as usize];
        chunk.len = len;
        chunk.behind = rest;
        rest
    }

    /// Makes one chunk of two that lie side by side.
    fn join(&mut self, first: u32, second: u32) {
        let Chunk { len, behind, .. } = self.chunks[second as usize];
        let chunk = &mut self.chunks[first as usize];
        chunk.len += len;
        chunk.behind = behind;
        if let Some(behind) = self.chunks.get_mut(behind as usize) {
            behind.before = first;
        }
        self.unused.push(second);
    }

    fn add(&mut self, chunk: Chunk) -> u32 {
        if let Some(slot) = self.unused.pop() {
            self.chunks[slot as usize] = chunk;
            return slot;
        }
        self.chunks.push(chunk);
        self.chunks.len() as u32 - 1
    }

    fn link(&mut self, slot: u32) {
        let class = class_of(self.chunks[slot as usize].len);
        let next = self.heads[class];
        if let Some(next) = self.chunks.get_mut(next as usize) {
            next.previous = slot;
        }
        let chunk = &mut self.chunks[slot as usize];
        chunk.previous = NONE;
        chunk.next = next;
        chunk.is_free = true;
        self.heads[class] = slot;
        self.filled[class / 64] |= 1 << (class % 64);
    }

    fn unlink(&mut self, slot: u32) {
        let Chunk {
            len,
            previous,
            next,
            ..
        } = self.chunks[slot as usize];
        if let Some(next) = self.chunks.get_mut(next as usize) {
            next.previous = previous;
        }
        match self.chunks.get_mut(previous as usize) {
            Some(previous) => previous.next = next,
            None => {
                let class = class_of(len);
                self.heads[class] = next;
                if next == NONE {
                    self.filled[class / 64] &= !(1 << (class % 64));
                }
            }
        }
    }

    fn filled_from(&self, class: usize) -> Option<usize> {
        let mut word = class / 64;
        let mut bits = self.filled.get(word)? & (u64::MAX << (class % 64));
        while bits == 0 {
            word += 1;
            bits = *self.filled.get(word)?;
        }
        Some(word * 64 + bits.trailing_zeros() as usize)
    }
}
