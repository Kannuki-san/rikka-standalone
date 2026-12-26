use std::sync::OnceLock;

use rikka_nt_com::{HResult, Outcome};
use rikka_nt_kernel::subsystem::{User, call_function, windows_functions};

#[derive(Clone, Copy, Debug)]
struct Functions {
    allocate: u64,
    lock: u64,
    unlock: u64,
    size: u64,
    release_medium: u64,
}

fn functions() -> Outcome<Functions> {
    static FOUND: OnceLock<Functions> = OnceLock::new();
    if let Some(found) = FOUND.get() {
        return Ok(*found);
    }
    let names = ["GlobalAlloc", "GlobalLock", "GlobalUnlock", "GlobalSize"];
    let [allocate, lock, unlock, size] = windows_functions("kernel32.dll", names)?;
    let [release_medium] = windows_functions("ole32.dll", ["ReleaseStgMedium"])?;
    let found = Functions {
        allocate,
        lock,
        unlock,
        size,
        release_medium,
    };
    Ok(*FOUND.get_or_init(|| found))
}

pub(crate) fn allocate(bytes: &[u8]) -> Outcome<u64> {
    const MOVEABLE_AND_ZERO: u64 = 0x42;
    let functions = functions()?;
    let len = bytes.len().max(1) as u64;
    let handle = call_function(functions.allocate, &[MOVEABLE_AND_ZERO, len])?;
    if handle == 0 {
        return Err(HResult::OUT_OF_MEMORY);
    }
    let at = call_function(functions.lock, &[handle])?;
    if at == 0 {
        return Err(HResult::OUT_OF_MEMORY);
    }
    let written = User::new(at).write_all(bytes);
    call_function(functions.unlock, &[handle])?;
    written?;
    Ok(handle)
}

pub(crate) fn read(handle: u64) -> Outcome<Vec<u8>> {
    let functions = functions()?;
    let len = call_function(functions.size, &[handle])? as usize;
    let at = call_function(functions.lock, &[handle])?;
    if at == 0 {
        return Err(HResult::FAILED);
    }
    let bytes = User::<u8>::new(at).read_all(len);
    call_function(functions.unlock, &[handle])?;
    Ok(bytes?)
}

pub(crate) fn release_medium(medium: u64) {
    let freed = functions().and_then(|functions| {
        call_function(functions.release_medium, &[medium]).map_err(HResult::from)
    });
    if let Err(error) = freed {
        tracing::debug!(?error, "failed to free medium");
    }
}
