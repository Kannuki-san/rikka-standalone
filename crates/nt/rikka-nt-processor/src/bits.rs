pub(crate) fn bits(known: &[(u32, bool)]) -> u64 {
    let held = known.iter().filter(|(_, holds)| *holds);
    held.fold(0, |bits, (bit, _)| bits | 1 << bit)
}
