use core::ptr::NonNull;

use super::tokens;
use crate::object;
use crate::process::Process;
use crate::status::{NO_TOKEN, SUCCESS};
use crate::thread::Thread;

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct Quality {
    len: u32,
    level: u32,
    tracking: u8,
    is_effective_only: u8,
}

#[repr(C)]
pub(super) struct ClientSecurity {
    quality: Quality,
    token: *mut u8,
    uses_token_itself: u8,
    itself_is_effective_only: u8,
    is_server_remote: u8,
    source: [u64; 5],
}

const _: () = assert!(size_of::<ClientSecurity>() == 0x48);

unsafe fn assume(thread: *mut Thread, token: Option<NonNull<u8>>) {
    unsafe {
        if let Some(token) = token {
            object::reference(token);
        }
        let token = token.map_or(core::ptr::null_mut(), NonNull::as_ptr);
        let before = Thread::assume(thread, token);
        if let Some(before) = NonNull::new(before) {
            object::dereference(before);
        }
    }
}

unsafe fn fill(
    to: *mut ClientSecurity,
    quality: *const Quality,
    token: *mut u8,
    is_remote: u8,
) -> u32 {
    if token.is_null() {
        return NO_TOKEN;
    }
    unsafe {
        let quality = quality.read();
        to.write(ClientSecurity {
            quality,
            token,
            uses_token_itself: 1,
            itself_is_effective_only: quality.is_effective_only,
            is_server_remote: is_remote,
            source: [0; 5],
        });
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn create(
    thread: *mut Thread,
    quality: *const Quality,
    is_remote: u8,
    to: *mut ClientSecurity,
) -> u32 {
    unsafe {
        let process: *mut Process = (*thread).process;
        fill(to, quality, tokens::effective(thread, process), is_remote)
    }
}

pub(super) unsafe extern "win64" fn create_from_subject(
    subject: *const tokens::Subject,
    quality: *const Quality,
    is_remote: u8,
    to: *mut ClientSecurity,
) -> u32 {
    unsafe {
        let token = tokens::Subject::token(subject);
        if let Some(token) = NonNull::new(token) {
            object::reference(token);
        }
        fill(to, quality, token, is_remote)
    }
}

pub(super) unsafe extern "win64" fn impersonate(
    client: *const ClientSecurity,
    thread: *mut Thread,
) -> u32 {
    let thread = if thread.is_null() {
        Thread::current()
    } else {
        thread
    };
    unsafe { assume(thread, NonNull::new((*client).token)) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn impersonate_plainly(
    client: *const ClientSecurity,
    thread: *mut Thread,
) {
    unsafe { impersonate(client, thread) };
}

pub(super) unsafe extern "win64" fn impersonate_token(
    thread: *mut Thread,
    token: *mut u8,
    _copies: u8,
    _is_effective_only: u8,
    _level: u32,
) -> u32 {
    unsafe { assume(thread, NonNull::new(token)) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn revert() {
    unsafe { assume(Thread::current(), None) };
}

pub(super) unsafe extern "win64" fn is_impersonating(thread: *const Thread) -> u8 {
    (!unsafe { Thread::assumed_token(thread) }.is_null()).into()
}
