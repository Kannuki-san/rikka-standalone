use core::mem::{offset_of, size_of};
use core::ptr;

use crate::dispatcher;
use crate::level::{self, PASSIVE};
use crate::list::ListEntry;
use crate::thread::Thread;
use crate::{client, cpu};

pub(crate) const LEVEL: level::Level = 1;
const KIND: u8 = 0x12;
const CURRENT_STATE: i32 = 2;
const USER_MODE: i8 = 1;

pub(crate) type NormalRoutine = unsafe extern "win64" fn(u64, u64, u64);
pub(crate) type KernelRoutine =
    unsafe extern "win64" fn(*mut Call, *mut Option<NormalRoutine>, *mut u64, *mut u64, *mut u64);
pub(crate) type RundownRoutine = unsafe extern "win64" fn(*mut Call);

#[derive(Debug)]
#[repr(C)]
pub(crate) struct Call {
    kind: u8,
    flags: u8,
    len: u8,
    spare: u8,
    more: u32,
    thread: *mut Thread,
    entry: ListEntry,
    kernel: KernelRoutine,
    rundown: Option<RundownRoutine>,
    normal: Option<NormalRoutine>,
    context: u64,
    arguments: [u64; 2],
    state_index: i8,
    mode: i8,
    is_inserted: u8,
}

const _: () = {
    assert!(size_of::<Call>() == 0x58);
    assert!(offset_of!(Call, context) == 0x38);
    assert!(offset_of!(Call, is_inserted) == 0x52);
};

pub(crate) struct Routines {
    pub(crate) kernel: KernelRoutine,
    pub(crate) rundown: Option<RundownRoutine>,
    pub(crate) normal: Option<NormalRoutine>,
}

unsafe fn call_in(entry: *mut ListEntry) -> *mut Call {
    unsafe { entry.byte_sub(offset_of!(Call, entry)).cast() }
}

impl Call {
    pub(crate) unsafe fn begin(
        this: *mut Self,
        thread: *mut Thread,
        state: i32,
        routines: Routines,
        mode: i8,
        context: u64,
    ) {
        let Routines {
            kernel,
            rundown,
            normal,
        } = routines;
        unsafe {
            let state_index = if state == CURRENT_STATE {
                (*thread).apc_state_index as i8
            } else {
                state as i8
            };
            this.write(Self {
                kind: KIND,
                flags: 0,
                len: size_of::<Self>() as u8,
                spare: 0,
                more: 0,
                thread,
                entry: ListEntry::NONE,
                kernel,
                rundown,
                normal,
                context: if normal.is_some() { context } else { 0 },
                arguments: [0; 2],
                state_index,
                mode: if normal.is_some() { mode } else { 0 },
                is_inserted: 0,
            });
        }
    }

    unsafe fn is_special(this: *const Self) -> bool {
        unsafe { (*this).normal.is_none() }
    }
}

pub(crate) unsafe fn queue(call: *mut Call, first: u64, second: u64) -> bool {
    unsafe {
        let thread = (*call).thread;
        if Thread::is_terminated(thread) || !client::settle(thread) {
            return false;
        }
        let ready = dispatcher::hold();
        if (*call).is_inserted != 0 {
            return false;
        }
        (*call).arguments = [first, second];
        (*call).is_inserted = 1;
        let is_special = Call::is_special(call);
        let head = &raw mut (*thread).apc_state.lists[0];
        let mut place = (*head).next;
        while !ptr::eq(place, head) && (!is_special || Call::is_special(call_in(place))) {
            place = (*place).next;
        }
        ListEntry::insert_before(place, &raw mut (*call).entry);
        (*thread).apc_state.kernel_pending = 1;
        let may_run = *Thread::special_apc_disable(thread) == 0
            && (is_special
                || *Thread::apc_disable(thread) == 0 && (*thread).apc_state.in_progress == 0);
        ready.interrupt(thread, may_run);
    }
    true
}

pub(crate) unsafe fn remove(call: *mut Call) -> bool {
    unsafe {
        let _ready = dispatcher::hold();
        let was_inserted = (*call).is_inserted != 0;
        if was_inserted {
            ListEntry::remove(&raw mut (*call).entry);
            (*call).is_inserted = 0;
        }
        was_inserted
    }
}

unsafe fn next(thread: *mut Thread) -> Option<*mut Call> {
    let _ready = dispatcher::hold();
    unsafe {
        (*thread).apc_state.kernel_pending = 0;
        let head = &raw mut (*thread).apc_state.lists[0];
        if ListEntry::is_empty(head) || *Thread::special_apc_disable(thread) != 0 {
            return None;
        }
        let call = call_in((*head).next);
        let is_held_back =
            (*thread).apc_state.in_progress != 0 || *Thread::apc_disable(thread) != 0;
        if !Call::is_special(call) && is_held_back {
            return None;
        }
        ListEntry::remove(&raw mut (*call).entry);
        (*call).is_inserted = 0;
        Some(call)
    }
}

unsafe fn deliver() {
    let thread = Thread::current();
    unsafe {
        while let Some(call) = next(thread) {
            let Call {
                kernel,
                mut normal,
                mut context,
                arguments: [mut first, mut second],
                mode,
                ..
            } = call.read();
            kernel(
                call,
                &raw mut normal,
                &raw mut context,
                &raw mut first,
                &raw mut second,
            );
            let Some(normal) = normal else {
                continue;
            };
            if mode == USER_MODE {
                client::call_program(thread, normal, [context, first, second]);
                continue;
            }
            (*thread).apc_state.in_progress = 1;
            level::lower(PASSIVE);
            normal(context, first, second);
            level::raise(LEVEL);
            (*thread).apc_state.in_progress = 0;
        }
    }
}

pub(crate) unsafe fn on_interrupt() {
    unsafe {
        cpu::enable_interrupts();
        deliver();
        cpu::disable_interrupts();
    }
}

pub(crate) unsafe fn consider() {
    let thread = Thread::current();
    unsafe {
        let head = &raw const (*thread).apc_state.lists[0];
        if !ListEntry::is_empty(head) {
            let ready = dispatcher::hold();
            (*thread).apc_state.kernel_pending = 1;
            ready.interrupt(thread, true);
        }
    }
}

pub(crate) unsafe fn run_down(thread: *mut Thread) {
    loop {
        let call = unsafe {
            let _ready = dispatcher::hold();
            let head = &raw mut (*thread).apc_state.lists[0];
            if ListEntry::is_empty(head) {
                return;
            }
            let call = call_in((*head).next);
            ListEntry::remove(&raw mut (*call).entry);
            (*call).is_inserted = 0;
            call
        };
        unsafe {
            if let Some(rundown) = (*call).rundown {
                rundown(call);
            } else {
                crate::memory::give_back(ptr::NonNull::new_unchecked(call.cast()));
            }
        }
    }
}
