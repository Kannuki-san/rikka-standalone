use std::sync::LazyLock;

#[derive(Clone, Copy, Debug)]
pub(super) struct Slots {
    pub(super) base: u32,
    pub(super) extra: u32,
}

const OFFSET_RUNS: [usize; 21] = [
    9, 0, 9, 7, 10, 15, 15, 20, 20, 30, 33, 40, 42, 45, 60, 73, 80, 85, 95, 105, 6,
];
const LENGTH_RUNS: [usize; 17] = [27, 4, 6, 4, 5, 2, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1];
const LONGEST_OFFSET: u32 = 0x7fff_ffff;
const LONGEST_LENGTH: u32 = 0x4001_08ab;

fn slots(runs: &[usize], end: u32) -> Vec<Slots> {
    let mut bases = Vec::new();
    let mut base = 0;
    for (power, run) in runs.iter().enumerate() {
        for _ in 0..*run {
            base += 1 << power;
            bases.push(base);
        }
    }
    let ends = bases.iter().skip(1).chain([&end]);
    bases
        .iter()
        .zip(ends)
        .map(|(base, end)| Slots {
            base: *base,
            extra: (end - base).ilog2(),
        })
        .collect()
}

pub(super) fn offsets() -> &'static [Slots] {
    static OFFSETS: LazyLock<Vec<Slots>> = LazyLock::new(|| slots(&OFFSET_RUNS, LONGEST_OFFSET));
    &OFFSETS
}

pub(super) fn lengths() -> &'static [Slots] {
    static LENGTHS: LazyLock<Vec<Slots>> = LazyLock::new(|| slots(&LENGTH_RUNS, LONGEST_LENGTH));
    &LENGTHS
}
