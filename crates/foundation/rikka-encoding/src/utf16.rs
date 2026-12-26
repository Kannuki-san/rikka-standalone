/// `text` as UTF-16 with the low byte of each unit first.
#[must_use]
pub fn to_utf16_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    if text.is_ascii() {
        bytes.extend(text.bytes().flat_map(|byte| [byte, 0]));
    } else {
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    bytes
}

/// The text of UTF-16 with the low byte of each unit first. An odd last byte is dropped, and
/// what is no text becomes U+FFFD.
#[must_use]
pub fn from_utf16_bytes_lossy(bytes: &[u8]) -> String {
    let units = bytes.as_chunks().0.iter();
    let units: Vec<u16> = units.map(|unit| u16::from_le_bytes(*unit)).collect();
    String::from_utf16_lossy(&units)
}
