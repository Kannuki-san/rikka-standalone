//! Restarts of Windows that programs ask for, mostly after they installed
//! something. No program is closed for them: the parts of the system end with
//! the last program, and start again with the next.

use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Library, LibraryFunction, plan_restart, set_last_error};

const NAME: &str = "rikkarestart.dll";
const SUCCESS: u32 = 0;
const ERROR_NO_SHUTDOWN_IN_PROGRESS: u32 = 1116;

/// What `advapi32.dll` leaves to this crate.
#[must_use]
pub fn restart_library() -> Library {
    let functions = function_table! {
        InitiateSystemShutdownA => start,
        InitiateSystemShutdownW => start,
        InitiateSystemShutdownExA => start_with_reason,
        InitiateSystemShutdownExW => start_with_reason,
        InitiateShutdownA => start_with_flags,
        InitiateShutdownW => start_with_flags,
        AbortSystemShutdownA => abort,
        AbortSystemShutdownW => abort,
    };
    let exports = functions
        .iter()
        .zip(1..)
        .map(|(function, ordinal)| LibraryFunction {
            name: Some(function.name),
            ordinal,
            function: *function,
        });
    Library {
        name: NAME,
        exports: exports.collect(),
        imports: Vec::new(),
        version: None,
    }
}

fn start(_machine: u64, _message: u64, _seconds: u32, _is_forced: u32, _restarts: u32) -> u32 {
    plan_restart(true);
    1
}

fn start_with_reason(
    machine: u64,
    message: u64,
    seconds: u32,
    is_forced: u32,
    restarts: u32,
    _reason: u32,
) -> u32 {
    start(machine, message, seconds, is_forced, restarts)
}

fn start_with_flags(_machine: u64, _message: u64, _seconds: u32, _flags: u32, _reason: u32) -> u32 {
    plan_restart(true);
    SUCCESS
}

fn abort(_machine: u64) -> u32 {
    let was_planned = plan_restart(false);
    if !was_planned {
        set_last_error(ERROR_NO_SHUTDOWN_IN_PROGRESS);
    }
    was_planned.into()
}
