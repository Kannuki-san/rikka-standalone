use core::ops::Range;
use core::ptr;
use core::sync::atomic::Ordering;

use rikka_nt_ring0_abi::{MUST_SHARE, PAGE_LEN, Service, program_page};

use crate::machine;
use crate::process::{self, Process};
use crate::space::{self, Rights};
use crate::status::{ACCESS_VIOLATION, NO_MEMORY};
use crate::thread::Thread;

pub(crate) const HIGHEST_ADDRESS: u64 = 0x7fff_fffe_ffff;
const MOST_ATTEMPTS: usize = 8;

fn current() -> Option<*mut Process> {
    let process = unsafe { (*Thread::current()).apc_state.process };
    let is_program = !process.is_null() && !ptr::eq(process, process::system());
    is_program.then_some(process)
}

unsafe fn bring(process: *mut Process, page: u64, writes: bool) -> Result<(), u32> {
    let id = unsafe { Process::id(process) };
    for _ in 0..MOST_ATTEMPTS {
        let spare = space::take_frame().ok_or(NO_MEMORY)?;
        match machine::serve(Service::BringPage, [id, page, spare, writes.into()]) {
            Ok(found) => {
                let is_shared = found & program_page::IS_SHARED != 0;
                if is_shared {
                    space::give_back_frames(spare);
                } else {
                    unsafe { (*process).has_snapshots.store(true, Ordering::Release) };
                }
                let rights = Rights {
                    writes: is_shared && found & program_page::WRITES != 0,
                    executes: false,
                };
                let frame = found & !(PAGE_LEN - 1);
                let root = unsafe { Process::tables(process) };
                let is_mapped = space::map_of_program(root, page, frame, rights, !is_shared);
                return if is_mapped { Ok(()) } else { Err(NO_MEMORY) };
            }
            Err(status) => {
                space::give_back_frames(spare);
                if status != MUST_SHARE {
                    return Err(status);
                }
                machine::serve_waiting(Service::ShareMemory, [id, page, PAGE_LEN])?;
            }
        }
    }
    Err(ACCESS_VIOLATION)
}

pub(crate) unsafe fn on_fault(address: u64, writes: bool) -> bool {
    let page = address & !(PAGE_LEN - 1);
    current().is_some_and(|process| unsafe { bring(process, page, writes) }.is_ok())
}

pub(crate) unsafe fn lock_pages(
    pages: &Range<u64>,
    writes: bool,
    mut tell: impl FnMut(usize, u64),
) -> Result<(), u32> {
    let process = current().ok_or(ACCESS_VIOLATION)?;
    let id = unsafe { Process::id(process) };
    let len = pages.end - pages.start;
    machine::serve_waiting(Service::ShareMemory, [id, pages.start, len])?;
    let count = (len / PAGE_LEN) as usize;
    for index in 0..count {
        let page = pages.start + index as u64 * PAGE_LEN;
        let frame = machine::serve(Service::HoldPage, [id, page, writes.into(), 0])?;
        tell(index, frame);
    }
    Ok(())
}

pub(crate) fn unlock_page(frame: u64) {
    let _ = machine::serve(Service::LetGoOfPage, [frame, 0, 0, 0]);
}

pub(crate) unsafe fn let_go_before_waiting() {
    const ONE: i32 = 1;
    if let Some(process) = current()
        && unsafe { (*process).users.load(Ordering::Acquire) } == ONE
    {
        unsafe { drop_snapshots(process) };
    }
}

pub(crate) unsafe fn drop_snapshots(process: *mut Process) {
    unsafe {
        if (*process).has_snapshots.swap(false, Ordering::AcqRel) {
            space::drop_snapshots(Process::tables(process));
        }
    }
}

pub(crate) struct Inside {
    process: *mut Process,
    before: *mut Process,
}

impl Inside {
    pub(crate) fn resume(process: *mut Process, before: *mut Process) -> Self {
        Self { process, before }
    }

    pub(crate) unsafe fn enter(process: *mut Process) -> Self {
        unsafe {
            let thread = Thread::current();
            let before = (*thread).apc_state.process;
            Process::add_user(process);
            (*thread).apc_state.process = process;
            Process::enter(process);
            Self { process, before }
        }
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        unsafe {
            (*Thread::current()).apc_state.process = self.before;
            Process::enter(self.before);
            Process::remove_user(self.process);
        }
    }
}
