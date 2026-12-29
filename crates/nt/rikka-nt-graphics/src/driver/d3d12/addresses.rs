use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_sync::RwLock;

#[derive(Clone, Copy, Debug)]
struct Range {
    start: u64,
    len: u64,
}

impl Range {
    const NOTHING: Self = Self { start: 0, len: 0 };

    fn rest(&self, address: u64) -> Option<u64> {
        let offset = address.wrapping_sub(self.start);
        (offset < self.len).then(|| self.len - offset)
    }
}

static BUFFERS: RwLock<BTreeMap<u64, Range>> = RwLock::new(BTreeMap::new());
static CHANGES: AtomicU64 = AtomicU64::new(0);

struct Found {
    changes: Cell<u64>,
    next: Cell<usize>,
    ranges: [Cell<Range>; Self::COUNT],
}

impl Found {
    const COUNT: usize = 4;

    const fn new() -> Self {
        Self {
            changes: Cell::new(0),
            next: Cell::new(0),
            ranges: [const { Cell::new(Range::NOTHING) }; Self::COUNT],
        }
    }

    fn rest(&self, address: u64) -> Option<u64> {
        let changes = CHANGES.load(Ordering::Acquire);
        if self.changes.get() == changes {
            let known = self.ranges.iter();
            if let Some(rest) = known.map(Cell::get).find_map(|range| range.rest(address)) {
                return Some(rest);
            }
        }
        let range = *BUFFERS.read().range(..=address).next_back()?.1;
        let rest = range.rest(address)?;
        if self.changes.replace(changes) != changes {
            self.ranges
                .iter()
                .for_each(|known| known.set(Range::NOTHING));
        }
        let next = self.next.get();
        self.ranges[next].set(range);
        self.next.set((next + 1) % Self::COUNT);
        Some(rest)
    }
}

thread_local! {
    static FOUND: Found = const { Found::new() };
}

pub(super) fn add(address: u64, len: u64) {
    let range = Range {
        start: address,
        len,
    };
    let mut buffers = BUFFERS.write();
    buffers.insert(address, range);
    CHANGES.fetch_add(1, Ordering::Release);
}

pub(super) fn remove(address: u64) {
    let mut buffers = BUFFERS.write();
    buffers.remove(&address);
    CHANGES.fetch_add(1, Ordering::Release);
}

pub(super) fn rest(address: u64) -> Option<u64> {
    FOUND.with(|found| found.rest(address))
}
