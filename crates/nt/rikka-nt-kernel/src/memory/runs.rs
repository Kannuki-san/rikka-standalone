use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub(crate) struct Runs<T> {
    starts: BTreeMap<usize, T>,
    end: usize,
}

impl<T: Copy + Eq> Runs<T> {
    pub(crate) fn new(range: Range<usize>, value: T) -> Self {
        Self {
            starts: BTreeMap::from([(range.start, value)]),
            end: range.end,
        }
    }

    pub(crate) fn run_at(&self, address: usize) -> Option<(Range<usize>, T)> {
        if address >= self.end {
            return None;
        }
        let (&start, &value) = self.starts.range(..=address).next_back()?;
        let end = self
            .starts
            .range(address + 1..)
            .next()
            .map_or(self.end, |(&next, _)| next);
        Some((start..end, value))
    }

    pub(crate) fn within(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, T)> {
        let mut at = range.start;
        std::iter::from_fn(move || {
            if at >= range.end {
                return None;
            }
            let (run, value) = self.run_at(at)?;
            let clipped = at..run.end.min(range.end);
            at = clipped.end;
            Some((clipped, value))
        })
    }

    pub(crate) fn set(&mut self, range: Range<usize>, value: T) {
        if range.is_empty() {
            return;
        }
        let after = self.run_at(range.end).map(|(_, value)| value);
        let covered: Vec<usize> = self
            .starts
            .range(range.clone())
            .map(|(&start, _)| start)
            .collect();
        for start in covered {
            self.starts.remove(&start);
        }
        let before = self
            .starts
            .range(..range.start)
            .next_back()
            .map(|(_, &value)| value);
        if before != Some(value) {
            self.starts.insert(range.start, value);
        }
        match after {
            Some(after) if after != value => {
                self.starts.insert(range.end, after);
            }
            Some(_) => {
                self.starts.remove(&range.end);
            }
            None => {}
        }
    }

    pub(crate) fn split_off(&mut self, at: usize) -> Self {
        let value = self.run_at(at).map(|(_, value)| value);
        let mut starts = self.starts.split_off(&at);
        if let Some(value) = value {
            starts.entry(at).or_insert(value);
        }
        let end = std::mem::replace(&mut self.end, at);
        Self { starts, end }
    }
}
