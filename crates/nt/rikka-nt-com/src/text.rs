use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{User, call_function, copy_out};

use crate::{HResult, Outcome};

/// Text as programs have it, with a zero behind it.
#[must_use]
pub fn encoded(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// The text at `at`, which ends with a zero.
///
/// # Errors
///
/// Fails when it cannot be read.
pub fn text_at(at: u64) -> Result<String, NtStatus> {
    User::<u16>::new(at).read_text()
}

/// Copies bytes into memory the program frees, from `CoTaskMemAlloc` at
/// `allocate`.
///
/// # Errors
///
/// Fails when there is no memory.
pub fn task_memory(allocate: u64, bytes: &[u8]) -> Outcome<u64> {
    let at = call_function(allocate, &[bytes.len() as u64])?;
    if at == 0 {
        return Err(HResult::OUT_OF_MEMORY);
    }
    copy_out(at, bytes)?;
    Ok(at)
}
