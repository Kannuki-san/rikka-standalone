use core::ops::Range;

const BITS: usize = u64::BITS as usize;

/// Which pages of a range are taken, and where each run that was taken at once
/// ends.
#[derive(Debug)]
pub struct PageMap<'a> {
    taken: &'a mut [u64],
    last: &'a mut [u64],
    len: usize,
    next: usize,
    free: usize,
}

fn bit(words: &[u64], at: usize) -> bool {
    words[at / BITS] >> (at % BITS) & 1 != 0
}

fn set(words: &mut [u64], at: usize, value: bool) {
    let mask = 1 << (at % BITS);
    if value {
        words[at / BITS] |= mask;
    } else {
        words[at / BITS] &= !mask;
    }
}

impl<'a> PageMap<'a> {
    /// How many words the map of so many pages needs.
    #[must_use]
    pub const fn words_for(pages: usize) -> usize {
        pages.div_ceil(BITS) * 2
    }

    /// A map of free pages, kept in `words`.
    ///
    /// # Panics
    ///
    /// Panics when there are fewer words than [`Self::words_for`] tells.
    #[must_use]
    pub fn new(words: &'a mut [u64], pages: usize) -> Self {
        words.fill(0);
        let (taken, last) = words.split_at_mut(Self::words_for(pages) / 2);
        assert!(last.len() >= taken.len());
        Self {
            taken,
            last,
            len: pages,
            next: 0,
            free: pages,
        }
    }

    /// How many pages the range has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[must_use]
    pub fn free(&self) -> usize {
        self.free
    }

    fn first_free(&self, within: Range<usize>) -> Option<usize> {
        let mut at = within.start;
        while at < within.end {
            let rest = !self.taken[at / BITS] >> (at % BITS);
            if rest != 0 {
                let found = at + rest.trailing_zeros() as usize;
                return (found < within.end).then_some(found);
            }
            at = (at / BITS + 1) * BITS;
        }
        None
    }

    fn first_taken(&self, within: Range<usize>) -> Option<usize> {
        let mut at = within.start;
        while at < within.end {
            let rest = self.taken[at / BITS] >> (at % BITS);
            if rest != 0 {
                let found = at + rest.trailing_zeros() as usize;
                return (found < within.end).then_some(found);
            }
            at = (at / BITS + 1) * BITS;
        }
        None
    }

    fn find(&self, count: usize, alignment: usize, within: Range<usize>) -> Option<usize> {
        let mut at = within.start;
        loop {
            let start = self.first_free(at..within.end)?;
            let start = start.checked_next_multiple_of(alignment)?;
            let end = start.checked_add(count).filter(|&end| end <= within.end)?;
            match self.first_taken(start..end) {
                Some(blocking) => at = blocking + 1,
                None => return Some(start),
            }
        }
    }

    /// Takes pages that follow each other, the first at a multiple of
    /// `alignment`.
    pub fn take(&mut self, count: usize, alignment: usize) -> Option<usize> {
        let found = self
            .take_within(count, alignment, self.next..self.len)
            .or_else(|| self.take_within(count, alignment, 0..self.len))?;
        self.next = (found + count) % self.len;
        Some(found)
    }

    /// Takes pages like [`Self::take`], all of them within a range.
    pub fn take_within(
        &mut self,
        count: usize,
        alignment: usize,
        within: Range<usize>,
    ) -> Option<usize> {
        if count == 0 || count > self.free {
            return None;
        }
        let within = within.start..within.end.min(self.len);
        let start = self.find(count, alignment.max(1), within)?;
        self.mark(start..start + count);
        Some(start)
    }

    fn mark(&mut self, pages: Range<usize>) {
        self.free -= pages.len();
        set(self.last, pages.end - 1, true);
        for page in pages {
            set(self.taken, page, true);
        }
    }

    /// Takes certain pages, or tells that some of them are taken.
    pub fn claim(&mut self, pages: Range<usize>) -> bool {
        let is_free =
            !pages.is_empty() && pages.end <= self.len && self.first_taken(pages.clone()).is_none();
        if is_free {
            self.mark(pages);
        }
        is_free
    }

    /// The pages that were taken at once from `start` on, or nothing when none
    /// were.
    #[must_use]
    pub fn run_at(&self, start: usize) -> Option<Range<usize>> {
        let begins = start < self.len
            && bit(self.taken, start)
            && (start == 0 || !bit(self.taken, start - 1) || bit(self.last, start - 1));
        if !begins {
            return None;
        }
        let end = (start..self.len).find(|&page| bit(self.last, page))?;
        Some(start..end + 1)
    }

    /// Gives back what was taken at once from `start` on, and tells what it
    /// was.
    pub fn give_back(&mut self, start: usize) -> Option<Range<usize>> {
        let pages = self.run_at(start)?;
        for page in pages.clone() {
            set(self.taken, page, false);
        }
        set(self.last, pages.end - 1, false);
        self.free += pages.len();
        Some(pages)
    }
}
