//! What the registry says of filters, for those who look for one that takes
//! a stream.

use rikka_nt_com::Guid;

/// Makes the `FilterData` of a filter with an input and an output, from the
/// types and subtypes of samples these take and give.
#[must_use]
pub fn filter_data(merit: u32, input: &[(Guid, Guid)], output: &[(Guid, Guid)]) -> Vec<u8> {
    const VERSION: u32 = 2;
    const HEAD_LEN: usize = 16;
    const PIN_LEN: usize = 24;
    const TYPE_LEN: usize = 16;
    const IS_OUTPUT: u32 = 8;
    let pins = [(input, 0), (output, IS_OUTPUT)];
    let type_count = input.len() + output.len();
    let guids_at = HEAD_LEN + pins.len() * PIN_LEN + type_count * TYPE_LEN;
    let mut guids: Vec<Guid> = Vec::new();
    let mut place = |guid: Guid| {
        let known = guids.iter().position(|known| *known == guid);
        let index = known.unwrap_or_else(|| {
            guids.push(guid);
            guids.len() - 1
        });
        (guids_at + index * size_of::<Guid>()) as u32
    };
    let marked = |index: usize, letters: &[u8; 3]| {
        let [a, b, c] = *letters;
        u32::from_le_bytes([b'0' + index as u8, a, b, c])
    };
    let mut words = vec![VERSION, merit, pins.len() as u32, 0];
    for (index, (types, flags)) in pins.into_iter().enumerate() {
        words.extend([marked(index, b"pi3"), flags, 0, types.len() as u32, 0, 0]);
        for (index, (major, subtype)) in types.iter().enumerate() {
            words.extend([marked(index, b"ty3"), 0, place(*major), place(*subtype)]);
        }
    }
    let mut bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    bytes.extend(guids.iter().flat_map(|guid| guid.0));
    bytes
}
