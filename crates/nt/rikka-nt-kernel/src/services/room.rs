use rikka_nt_abi::{NtStatus, Plain};

use crate::cpu::User;

const PROBED_END: u64 = 0x7fff_ffff_0000;
const PAGE: u64 = 0x1000;

pub(super) fn check(at: User<u8>, len: u64, alignment: u64) -> Result<(), NtStatus> {
    if len == 0 {
        return Ok(());
    }
    if !at.address().is_multiple_of(alignment) {
        return Err(NtStatus::DATATYPE_MISALIGNMENT);
    }
    match at.address().checked_add(len) {
        Some(end) if end <= PROBED_END => Ok(()),
        _ => Err(NtStatus::ACCESS_VIOLATION),
    }
}

pub(super) fn touch(at: User<u8>, len: u64, alignment: u64) -> Result<(), NtStatus> {
    check(at, len, alignment)?;
    let (start, end) = (at.address(), at.address() + len);
    let next_pages = (start / PAGE * PAGE + PAGE..end).step_by(PAGE as usize);
    (len != 0)
        .then_some(start)
        .into_iter()
        .chain(next_pages)
        .try_for_each(|address| touch_value(User::<u8>::new(address)))
}

pub(super) fn touch_len(returned: User<u32>) -> Result<(), NtStatus> {
    returned.given().map_or(Ok(()), touch_value)
}

fn touch_value<T: Plain>(at: User<T>) -> Result<(), NtStatus> {
    if at.address() >= PROBED_END {
        return Err(NtStatus::ACCESS_VIOLATION);
    }
    at.write(at.read()?)
}
