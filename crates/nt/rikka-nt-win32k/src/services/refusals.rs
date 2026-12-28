use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{Reply, set_last_error};

use super::{session, window};

pub(super) fn fails<const ERROR: u32>() -> bool {
    set_last_error(ERROR);
    false
}

pub(super) fn fails_for_window<const ERROR: u32>(handle: u64) -> bool {
    if session().is_some_and(|session| window(session, handle).is_some()) {
        set_last_error(ERROR);
    }
    false
}

pub(super) fn refuses<const STATUS: u32>() -> Reply {
    Err(NtStatus(STATUS))
}

pub(super) fn has_none() -> u64 {
    0
}

pub(super) fn has_no_such() -> u32 {
    u32::MAX
}
