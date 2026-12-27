use core::cmp::Ordering;

use rikka_nt_ring0_abi::KERNEL_BASE;

pub(crate) const HEADERS_AT: u64 = 0x3c;
const START_AT: u64 = 0x28;
const LEN_AT: u64 = 0x50;
const EXPORTS_AT: u64 = 0x88;

fn half(at: u64) -> u64 {
    let place = (KERNEL_BASE + at) as *const u32;
    unsafe { place.read_unaligned() }.into()
}

pub(crate) fn len() -> u64 {
    half(half(HEADERS_AT) + LEN_AT)
}

pub(crate) fn export(name: &[u16]) -> Option<u64> {
    const NAME_COUNT_AT: u64 = 24;
    const FUNCTIONS_AT: u64 = 28;
    const NAMES_AT: u64 = 32;
    const ORDINALS_AT: u64 = 36;
    let directory = half(half(HEADERS_AT) + EXPORTS_AT);
    let table = |at: u64| half(directory + at);
    let (mut low, mut high) = (0, table(NAME_COUNT_AT));
    while low < high {
        let middle = low.midpoint(high);
        let text = (KERNEL_BASE + half(table(NAMES_AT) + middle * 4)) as *const u8;
        let letters = (0..).map(|at| unsafe { text.add(at).read() });
        let known = letters.take_while(|&letter| letter != 0).map(u16::from);
        match known.cmp(name.iter().copied()) {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => {
                let ordinal = half(table(ORDINALS_AT) + middle * 2) & 0xffff;
                return Some(KERNEL_BASE + half(table(FUNCTIONS_AT) + ordinal * 4));
            }
        }
    }
    None
}

pub(crate) fn start() -> u64 {
    KERNEL_BASE + half(half(HEADERS_AT) + START_AT)
}
