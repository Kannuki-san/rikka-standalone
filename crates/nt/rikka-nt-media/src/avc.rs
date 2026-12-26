//! What containers and DirectShow say of streams of H.264 whose units tell
//! their lengths.

const SEQUENCE: u8 = 7;
const PICTURE: u8 = 8;

/// Makes the description containers have, `AVCDecoderConfigurationRecord`, of
/// units that follow the 16 bits of their lengths each. In the stream, a
/// length takes `prefix_len` bytes.
#[must_use]
pub fn configuration(units: &[u8], prefix_len: u32) -> Option<Vec<u8>> {
    const VERSION: u8 = 1;
    const PROFILE: std::ops::Range<usize> = 1..4;
    let mut rest = units;
    let mut sequences = Vec::new();
    let mut pictures = Vec::new();
    while let Some((len, after)) = rest.split_first_chunk() {
        let unit = after.get(..usize::from(u16::from_be_bytes(*len)))?;
        match unit.first()? & 0x1f {
            SEQUENCE => sequences.push(unit),
            PICTURE => pictures.push(unit),
            _ => {}
        }
        rest = &after[unit.len()..];
    }
    let mut record = vec![VERSION];
    record.extend(sequences.first()?.get(PROFILE)?);
    record.push(0xfc | prefix_len.checked_sub(1)? as u8 & 3);
    record.push(0xe0 | sequences.len() as u8);
    append(&mut record, &sequences);
    record.push(pictures.len() as u8);
    append(&mut record, &pictures);
    Some(record)
}

fn append(record: &mut Vec<u8>, units: &[&[u8]]) {
    for unit in units {
        record.extend((unit.len() as u16).to_be_bytes());
        record.extend(*unit);
    }
}

/// The other way round: the units of such a description, and how many bytes a
/// length takes in the stream.
#[must_use]
pub fn units(record: &[u8]) -> Option<(Vec<u8>, u32)> {
    const PREFIX_AT: usize = 4;
    const COUNT_AT: usize = 5;
    let prefix_len = u32::from(record.get(PREFIX_AT)? & 3) + 1;
    let mut units = Vec::new();
    let mut at = COUNT_AT;
    for mask in [0x1f, 0xff] {
        let count = record.get(at)? & mask;
        at += 1;
        for _ in 0..count {
            let len = u16::from_be_bytes(*record.get(at..)?.first_chunk()?);
            let end = at + 2 + usize::from(len);
            units.extend(record.get(at..end)?);
            at = end;
        }
    }
    Some((units, prefix_len))
}
