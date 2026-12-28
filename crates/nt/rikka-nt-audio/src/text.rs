use rikka_nt_com::{HResult, Outcome, encoded};
use rikka_nt_kernel::subsystem::{User, Width, library_import};

use crate::library::{DEVICES, SESSIONS, TASK_ALLOCATE};

pub(crate) fn task_memory(bytes: &[u8]) -> Outcome<u64> {
    let allocate = library_import(DEVICES, TASK_ALLOCATE)
        .or_else(|| library_import(SESSIONS, TASK_ALLOCATE))
        .ok_or(HResult::FAILED)?;
    rikka_nt_com::task_memory(allocate, bytes)
}

pub(crate) fn give(text: &str, to: User<u64>) -> Outcome {
    if to.is_null() {
        return Err(HResult::POINTER);
    }
    let at = task_memory(&encoded(text))?;
    Width::of_process().write(to.address(), at)?;
    Ok(HResult::OK)
}
