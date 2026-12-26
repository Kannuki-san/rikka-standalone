use std::cell::Cell;
use std::io;
use std::sync::atomic::{AtomicU8, AtomicU32};

use rikka_nt_abi::Context;

use super::{Frame, segment};
use crate::thread::Thread;

pub(crate) const BLOCK_LEN: usize = 0x1000;

#[derive(Debug)]
#[repr(C)]
pub(crate) struct ThreadBlock {
    pub(super) kernel_stack: u64,
    pub(super) frame: *mut Frame,
    pub(super) host_return: u64,
    pub(super) callback: u64,
    pub(super) selector: AtomicU8,
    pub(super) is_blocking: AtomicU8,
    pub(super) own: u64,
    pub(super) resuming: u64,
    pub(super) vectors: u64,
    pub(super) thread: *const Thread,
    pub(super) requests: *const AtomicU32,
    pub(super) user_base: u64,
    pub(super) kernel_base: u64,
    pub(super) far_target: u32,
    far_selector: u16,
}

const SET_BASE: libc::c_int = 0x1001;

thread_local! {
    static HAS_BLOCK: Cell<bool> = const { Cell::new(false) };
}

fn set_base(address: u64) -> io::Result<()> {
    if unsafe { libc::syscall(libc::SYS_arch_prctl, SET_BASE, address) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(crate) fn attach(environment: u64, narrow: Option<u64>) -> io::Result<()> {
    set_base(environment)?;
    if let Some(narrow) = narrow {
        let block = unsafe { &mut *((environment as usize - BLOCK_LEN) as *mut ThreadBlock) };
        segment::load(
            narrow,
            environment as usize - BLOCK_LEN + size_of::<ThreadBlock>(),
        )?;
        block.user_base = narrow;
        block.kernel_base = segment::base();
    }
    HAS_BLOCK.set(true);
    Ok(())
}

pub(crate) fn detach() -> io::Result<()> {
    HAS_BLOCK.set(false);
    set_base(0)
}

pub(crate) fn has_block() -> bool {
    HAS_BLOCK.get()
}

pub(super) const KERNEL: u8 = 0;
pub(super) const USER: u8 = 1;

impl ThreadBlock {
    pub(crate) fn new(own: u64) -> Self {
        Self {
            kernel_stack: 0,
            frame: std::ptr::null_mut(),
            host_return: 0,
            callback: 0,
            selector: AtomicU8::new(KERNEL),
            is_blocking: AtomicU8::new(0),
            own,
            resuming: 0,
            vectors: 0,
            thread: std::ptr::null(),
            requests: std::ptr::null(),
            user_base: 0,
            kernel_base: 0,
            far_target: 0,
            far_selector: Context::NARROW_CODE_SELECTOR,
        }
    }

    pub(crate) fn part(&mut self) {
        static NOTHING: AtomicU32 = AtomicU32::new(0);
        self.requests = &raw const NOTHING;
    }

    pub(crate) fn join(&mut self, thread: &Thread) {
        self.thread = thread;
        self.requests = thread.requests();
    }
}
