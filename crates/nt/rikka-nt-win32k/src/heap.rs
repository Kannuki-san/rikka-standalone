use std::collections::BTreeMap;
use std::ops::Range;

const ALIGNMENT: usize = 16;

#[derive(Debug)]
pub(crate) struct Heap {
    free: BTreeMap<usize, usize>,
    used: BTreeMap<usize, usize>,
}

impl Heap {
    pub(crate) fn new(area: Range<usize>) -> Self {
        Self {
            free: BTreeMap::from([(area.start, area.len())]),
            used: BTreeMap::new(),
        }
    }

    pub(crate) fn allocate(&mut self, len: usize) -> Option<usize> {
        let len = len.max(1).next_multiple_of(ALIGNMENT);
        let (&at, &available) = self.free.iter().find(|&(_, &available)| available >= len)?;
        self.free.remove(&at);
        if available > len {
            self.free.insert(at + len, available - len);
        }
        self.used.insert(at, len);
        Some(at)
    }

    pub(crate) fn free(&mut self, at: usize) {
        let Some(mut len) = self.used.remove(&at) else {
            return;
        };
        let mut start = at;
        if let Some(after) = self.free.remove(&(at + len)) {
            len += after;
        }
        if let Some((&before, &before_len)) = self.free.range(..at).next_back()
            && before + before_len == at
        {
            start = before;
            len += before_len;
        }
        self.free.insert(start, len);
    }
}
