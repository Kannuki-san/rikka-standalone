use crate::{Error, Result};

pub(crate) fn array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    let end = at.checked_add(N).ok_or(Error::Truncated)?;
    bytes
        .get(at..end)
        .and_then(|found| found.try_into().ok())
        .ok_or(Error::Truncated)
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    array(bytes, at).map(u16::from_le_bytes)
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    array(bytes, at).map(u32::from_le_bytes)
}

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> Result<u64> {
    array(bytes, at).map(u64::from_le_bytes)
}

pub(crate) fn text_at(bytes: &[u8], at: usize) -> Result<&[u8]> {
    let rest = bytes.get(at..).ok_or(Error::Truncated)?;
    let end = rest
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(Error::Truncated)?;
    Ok(&rest[..end])
}
