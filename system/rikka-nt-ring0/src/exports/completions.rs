use core::mem::size_of;
use core::ptr;

use super::kernel;
use crate::dispatcher::{self, Header, kind};
use crate::level::Spin;
use crate::list::ListEntry;
use crate::processor;
use crate::status::SUCCESS;

#[repr(C)]
pub(super) struct Completions {
    header: Header,
    entries: ListEntry,
    running: u32,
    most_running: u32,
    threads: ListEntry,
}

const _: () = assert!(size_of::<Completions>() == 0x40);

static ENTRIES: Spin<()> = Spin::new(());

pub(super) unsafe extern "win64" fn begin(queue: *mut Completions, most_running: u32) {
    unsafe {
        Header::begin(&raw mut (*queue).header, kind::QUEUE, 0);
        ListEntry::begin(&raw mut (*queue).entries);
        ListEntry::begin(&raw mut (*queue).threads);
        (*queue).running = 0;
        (*queue).most_running = if most_running == 0 {
            processor::online()
        } else {
            most_running
        };
    }
}

unsafe fn insert(queue: *mut Completions, entry: *mut ListEntry, is_first: bool) -> i32 {
    unsafe {
        {
            let _entries = ENTRIES.lock();
            let head = &raw mut (*queue).entries;
            let place = if is_first { (*head).next } else { head };
            ListEntry::insert_before(place, entry);
        }
        dispatcher::add_signal(&raw mut (*queue).header, 1)
    }
}

pub(super) unsafe extern "win64" fn insert_last(
    queue: *mut Completions,
    entry: *mut ListEntry,
) -> i32 {
    unsafe { insert(queue, entry, false) }
}

pub(super) unsafe extern "win64" fn insert_first(
    queue: *mut Completions,
    entry: *mut ListEntry,
) -> i32 {
    unsafe { insert(queue, entry, true) }
}

unsafe fn take(queue: *mut Completions) -> *mut ListEntry {
    let _entries = ENTRIES.lock();
    unsafe {
        let entry = (*queue).entries.next;
        ListEntry::remove(entry);
        entry
    }
}

pub(super) unsafe extern "win64" fn remove(
    queue: *mut Completions,
    mode: u8,
    timeout: *const i64,
) -> u64 {
    unsafe {
        match kernel::wait_for_one(queue.cast(), 0, mode, 0, timeout) {
            SUCCESS => take(queue) as u64,
            status => status.into(),
        }
    }
}

pub(super) unsafe extern "win64" fn remove_several(
    queue: *mut Completions,
    mode: u8,
    is_alertable: u8,
    timeout: *const i64,
    to: *mut *mut ListEntry,
    room: u32,
) -> u32 {
    let now = 0_i64;
    unsafe {
        let first = kernel::wait_for_one(queue.cast(), 0, mode, is_alertable, timeout);
        if first != SUCCESS {
            to.write(first as usize as *mut ListEntry);
            return 1;
        }
        to.write(take(queue));
        let mut count = 1;
        while count < room
            && kernel::wait_for_one(queue.cast(), 0, mode, 0, &raw const now) == SUCCESS
        {
            to.add(count as usize).write(take(queue));
            count += 1;
        }
        count
    }
}

pub(super) unsafe extern "win64" fn state(queue: *const Completions) -> i32 {
    unsafe { Header::signal(&raw const (*queue).header) }
}

pub(super) unsafe extern "win64" fn run_down(queue: *mut Completions) -> *mut ListEntry {
    unsafe {
        dispatcher::set_signal(&raw mut (*queue).header, 0);
        let _entries = ENTRIES.lock();
        let head = &raw mut (*queue).entries;
        if ListEntry::is_empty(head) {
            return ptr::null_mut();
        }
        let first = (*head).next;
        ListEntry::remove(head);
        ListEntry::begin(head);
        first
    }
}
