use rikka_nt_abi::NtStatus;

pub(crate) use rikka_encoding::{from_utf16_bytes_lossy, to_utf16_bytes};

/// Reads UTF-16 text as it lies in memory; an odd last byte is dropped, as
/// Windows does.
pub fn from_utf16_bytes(bytes: &[u8]) -> Result<String, NtStatus> {
    let units = bytes.as_chunks::<2>().0;
    if units.iter().all(|[low, high]| *high == 0 && low.is_ascii()) {
        return Ok(units.iter().map(|[low, _]| char::from(*low)).collect());
    }
    String::from_utf16(&units_of(bytes)).map_err(|_| NtStatus::OBJECT_NAME_INVALID)
}

pub(crate) fn units_of(bytes: &[u8]) -> Vec<u16> {
    let (units, _) = bytes.as_chunks();
    units.iter().map(|unit| u16::from_le_bytes(*unit)).collect()
}
