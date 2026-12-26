use std::io;
use std::thread::{Builder, JoinHandle};

use crate::heap::Private;

const ALTERNATE_STACK_LEN: usize = 256 << 10;

struct AlternateStack {
    _memory: Vec<u8>,
}

impl AlternateStack {
    fn install() -> Self {
        let mut memory: Vec<u8> = Vec::with_capacity(ALTERNATE_STACK_LEN);
        let stack = libc::stack_t {
            ss_sp: memory.as_mut_ptr().cast(),
            ss_flags: 0,
            ss_size: ALTERNATE_STACK_LEN,
        };
        unsafe { libc::sigaltstack(&raw const stack, std::ptr::null_mut()) };
        Self { _memory: memory }
    }
}

impl Drop for AlternateStack {
    fn drop(&mut self) {
        let none = libc::stack_t {
            ss_sp: std::ptr::null_mut(),
            ss_flags: libc::SS_DISABLE,
            ss_size: ALTERNATE_STACK_LEN,
        };
        unsafe { libc::sigaltstack(&raw const none, std::ptr::null_mut()) };
    }
}

/// Starts a thread that works on what processes share.
///
/// What the standard library allocates for a thread is reached from statics,
/// which differ from process to process, so that has to stay private.
///
/// # Errors
///
/// Fails when Linux makes no thread.
pub fn spawn<T: Send + 'static>(
    builder: Builder,
    body: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    let _private = Private::enter();
    builder.spawn(move || {
        let _stack = AlternateStack::install();
        let _shared = Private::leave();
        body()
    })
}
