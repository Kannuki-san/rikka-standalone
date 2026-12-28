use crate::read::{u16_at, u32_at, u64_at};
use crate::{Directory, Error, Headers, Machine, Result};

const BLOCK_HEADER_LEN: usize = 8;
const ABSOLUTE: u8 = 0;
const HIGH_LOW: u8 = 3;
const DIR64: u8 = 10;

/// Moves an image that is laid out in `bytes` to `base`, in its addresses and
/// in its headers.
pub fn relocate(bytes: &mut [u8], headers: &mut Headers, base: u64) -> Result<()> {
    let delta = base.wrapping_sub(headers.preferred_base);
    if delta == 0 {
        return Ok(());
    }
    match headers.directory(Directory::Relocation) {
        Some((address, len)) => {
            let start = address as usize;
            apply_blocks(bytes, start, start + len as usize, delta)?;
        }
        None if !headers.is_relocatable() => return Err(Error::Fixed),
        None => {}
    }
    match headers.machine {
        Machine::X64 => write(bytes, headers.base_offset, &base.to_le_bytes())?,
        Machine::X86 => write(bytes, headers.base_offset, &(base as u32).to_le_bytes())?,
    }
    headers.preferred_base = base;
    Ok(())
}

fn apply_blocks(bytes: &mut [u8], mut at: usize, end: usize, delta: u64) -> Result<()> {
    while at + BLOCK_HEADER_LEN <= end {
        let page = u32_at(bytes, at)? as usize;
        let len = u32_at(bytes, at + 4)? as usize;
        if len < BLOCK_HEADER_LEN {
            break;
        }
        for entry in (at + BLOCK_HEADER_LEN..(at + len).min(end)).step_by(2) {
            let entry = u16_at(bytes, entry)?;
            let target = page + usize::from(entry & 0xfff);
            match (entry >> 12) as u8 {
                ABSOLUTE => {}
                HIGH_LOW => {
                    let moved = u32_at(bytes, target)?.wrapping_add(delta as u32);
                    write(bytes, target, &moved.to_le_bytes())?;
                }
                DIR64 => {
                    let moved = u64_at(bytes, target)?.wrapping_add(delta);
                    write(bytes, target, &moved.to_le_bytes())?;
                }
                other => return Err(Error::Relocation(other)),
            }
        }
        at += len;
    }
    Ok(())
}

fn write(bytes: &mut [u8], at: usize, value: &[u8]) -> Result<()> {
    bytes
        .get_mut(at..at + value.len())
        .ok_or(Error::Truncated)?
        .copy_from_slice(value);
    Ok(())
}
