use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::Context;

use super::entry::{Frame, SERVICE_COUNT};
use super::interrupt::attend;
use crate::process::Process;
use crate::services;
use crate::session::Session;

const UNKNOWN: u64 = 0;
const NOT_OF_WINDOWS: u64 = 1;

pub(super) static CALLBACK: AtomicU64 = AtomicU64::new(0);
static RETURNS: [AtomicU64; SERVICE_COUNT] = [const { AtomicU64::new(UNKNOWN) }; SERVICE_COUNT];

pub(crate) fn instrument(callback: u64) {
    CALLBACK.store(callback, Ordering::Release);
}

pub(super) fn redirected(target: u64) -> u64 {
    match CALLBACK.load(Ordering::Acquire) {
        0 => target,
        callback => callback,
    }
}

pub(crate) fn enter(context: &mut Context, target: u64) {
    let callback = redirected(target);
    context.rip = callback;
    if callback != target {
        context.r10 = target;
    }
}

fn library_base(library: &str) -> Option<u64> {
    let images = Process::current().memory.images();
    let mut images = images.into_iter().filter(|image| {
        let name = image.path.file_name();
        name.is_some_and(|name| name.eq_ignore_ascii_case(library))
    });
    images.next().map(|image| image.base as u64)
}

fn find_return(number: u32) -> Option<u64> {
    let stub = services::stub_of(number)?;
    let base = if stub.is_of_subsystem {
        library_base(Session::current().subsystem.as_ref()?.library())?
    } else {
        Session::current().dispatchers.ntdll
    };
    Some(base + u64::from(stub.address) + rikka_nt_image::STUB_RETURN_AT as u64)
}

fn return_of(number: u64) -> Option<u64> {
    let known = &RETURNS[number as usize];
    let address = match known.load(Ordering::Relaxed) {
        UNKNOWN => {
            let found = find_return(number as u32).unwrap_or(NOT_OF_WINDOWS);
            known.store(found, Ordering::Relaxed);
            found
        }
        address => address,
    };
    (address != NOT_OF_WINDOWS).then_some(address)
}

pub(super) unsafe extern "sysv64" fn leave_instrumented(frame: &mut Frame, result: u64) -> u64 {
    let result = unsafe { attend(frame, result) };
    let is_of_windows = if frame.is_by_instruction() {
        true
    } else {
        let behind_stub = return_of(frame.number);
        frame.turn_into_instruction(behind_stub);
        behind_stub.is_some()
    };
    let callback = CALLBACK.load(Ordering::Acquire);
    if is_of_windows && callback != 0 {
        frame.redirect(callback);
    }
    result
}
