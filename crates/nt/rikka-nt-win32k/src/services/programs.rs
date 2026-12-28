use rikka_nt_abi::Handle;
use rikka_nt_kernel::subsystem::{
    Deadline, ObjectRef, User, monotonic_nanoseconds, process_id, set_last_error, wait_with_event,
};

use super::session;
use crate::threads;

pub(super) fn wait_until_idle(process: u32, milliseconds: u32, _is_shared: bool) -> u32 {
    const DONE: u32 = 0;
    const TIMEOUT: u32 = 0x102;
    const FAILED: u32 = u32::MAX;
    const FOREVER: u32 = u32::MAX;
    const ERROR_INVALID_HANDLE: u32 = 6;
    const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;
    let (Some(session), Ok(object)) = (session(), ObjectRef::process(process)) else {
        set_last_error(ERROR_INVALID_HANDLE);
        return FAILED;
    };
    if process == process_id() {
        return DONE;
    }
    let Ok(idle) = session.threads.idle_event(process) else {
        return FAILED;
    };
    let deadline = if milliseconds == FOREVER {
        Deadline::Never
    } else {
        let limit = u64::from(milliseconds) * NANOSECONDS_PER_MILLISECOND;
        Deadline::Monotonic(monotonic_nanoseconds() + limit)
    };
    const EXITED: usize = 0;
    match wait_with_event(&[object], &idle, deadline) {
        Ok(Some(EXITED)) | Err(_) => FAILED,
        Ok(Some(_)) => DONE,
        Ok(None) => TIMEOUT,
    }
}

pub(super) fn resource_count(process: Handle, kind: u32) -> u32 {
    const GRAPHICS: u32 = 0;
    const WINDOW_MANAGER: u32 = 1;
    const CURRENT: u64 = u64::MAX;
    let Some(session) = session() else {
        return 0;
    };
    let process = if process.0 == CURRENT {
        Some(process_id())
    } else {
        let object = ObjectRef::from_handle(process).ok();
        object.and_then(|object| object.process_id())
    };
    let Some(process) = process else {
        return 0;
    };
    match kind {
        GRAPHICS => session.gdi.count_of(process) as u32,
        WINDOW_MANAGER => {
            let windows = session.windows.lock();
            let own = windows.iter().filter(|window| window.process == process);
            own.count() as u32
        }
        _ => 0,
    }
}

pub(super) fn set_extra(extra: u64) -> u64 {
    let thread = session().and_then(|session| threads::current(session).ok());
    thread.map_or(0, |thread| {
        thread
            .extra
            .swap(extra, std::sync::atomic::Ordering::Relaxed)
    })
}

pub(super) fn default_layout(to: User<u32>) -> bool {
    to.write(0).is_ok()
}

pub(super) fn reply(answer: u64) -> bool {
    let thread = session().and_then(|session| threads::current(session).ok());
    thread.is_some_and(|thread| crate::messages::reply_early(&thread, answer))
}

pub(super) fn change_filter(
    _handle: u64,
    _message: u32,
    _action: u32,
    status: User<[u32; 2]>,
) -> bool {
    const LEN: u32 = 8;
    status
        .given()
        .is_none_or(|status| status.write([LEN, 0]).is_ok())
}
