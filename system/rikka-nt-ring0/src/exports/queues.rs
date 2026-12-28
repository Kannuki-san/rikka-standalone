use core::mem::{offset_of, transmute};
use core::ptr;

use crate::driver::Driver;
use crate::io::{self, Device, Irp};
use crate::level::Spin;
use crate::list::ListEntry;

const KIND: i16 = 0x14;

#[repr(C)]
pub(super) struct Queue {
    kind: i16,
    len: i16,
    line: ListEntry,
    lock: u64,
    is_busy: u8,
}

#[repr(C)]
pub(super) struct Entry {
    line: ListEntry,
    key: u32,
    is_inserted: u8,
}

const _: () = assert!(size_of::<Queue>() == 0x28);

static QUEUES: Spin<()> = Spin::new(());

unsafe fn entry_in(line: *mut ListEntry) -> *mut Entry {
    unsafe { line.byte_sub(offset_of!(Entry, line)).cast() }
}

pub(super) unsafe extern "win64" fn begin(queue: *mut Queue) {
    unsafe {
        (*queue).kind = KIND;
        (*queue).len = size_of::<Queue>() as i16;
        (*queue).lock = 0;
        (*queue).is_busy = 0;
        ListEntry::begin(&raw mut (*queue).line);
    }
}

unsafe fn insert(queue: *mut Queue, entry: *mut Entry, key: Option<u32>) -> u8 {
    let _queues = QUEUES.lock();
    unsafe {
        if (*queue).is_busy == 0 {
            (*queue).is_busy = 1;
            (*entry).is_inserted = 0;
            return 0;
        }
        let head = &raw mut (*queue).line;
        let place = match key {
            Some(key) => {
                (*entry).key = key;
                let mut entries = ListEntry::iterate(head);
                entries
                    .find(|&line| (*entry_in(line)).key > key)
                    .unwrap_or(head)
            }
            None => head,
        };
        ListEntry::insert_before(place, &raw mut (*entry).line);
        (*entry).is_inserted = 1;
    }
    1
}

unsafe fn remove(queue: *mut Queue, least: u32) -> *mut Entry {
    let _queues = QUEUES.lock();
    unsafe {
        let head = &raw mut (*queue).line;
        if ListEntry::is_empty(head) {
            (*queue).is_busy = 0;
            return ptr::null_mut();
        }
        let mut entries = ListEntry::iterate(head);
        let line = entries
            .find(|&line| (*entry_in(line)).key >= least)
            .unwrap_or((*head).next);
        ListEntry::remove(line);
        let entry = entry_in(line);
        (*entry).is_inserted = 0;
        entry
    }
}

pub(super) unsafe extern "win64" fn insert_last(queue: *mut Queue, entry: *mut Entry) -> u8 {
    unsafe { insert(queue, entry, None) }
}

pub(super) unsafe extern "win64" fn insert_by_key(
    queue: *mut Queue,
    entry: *mut Entry,
    key: u32,
) -> u8 {
    unsafe { insert(queue, entry, Some(key)) }
}

pub(super) unsafe extern "win64" fn remove_first(queue: *mut Queue) -> *mut Entry {
    unsafe { remove(queue, 0) }
}

pub(super) unsafe extern "win64" fn remove_by_key(queue: *mut Queue, key: u32) -> *mut Entry {
    unsafe { remove(queue, key) }
}

pub(super) unsafe extern "win64" fn remove_entry(_queue: *mut Queue, entry: *mut Entry) -> u8 {
    let _queues = QUEUES.lock();
    unsafe {
        let was_inserted = (*entry).is_inserted;
        if was_inserted != 0 {
            ListEntry::remove(&raw mut (*entry).line);
            (*entry).is_inserted = 0;
        }
        was_inserted
    }
}

unsafe fn begin_packet(device: *mut Device, irp: *mut Irp) {
    type StartIo = unsafe extern "win64" fn(*mut Device, *mut Irp);
    unsafe {
        io::set_current(device, irp);
        let start = Driver::start_io(Device::driver(device));
        if start != 0 {
            let start: StartIo = transmute(start);
            start(device, irp);
        }
    }
}

pub(super) unsafe extern "win64" fn start_packet(
    device: *mut Device,
    irp: *mut Irp,
    key: *const u32,
    cancel: u64,
) {
    unsafe {
        if cancel != 0 {
            Irp::set_cancel(irp, cancel);
        }
        let entry = Irp::queue_entry(irp).cast::<Entry>();
        let key = key.as_ref().copied();
        if insert(io::queue_of(device).cast(), entry, key) == 0 {
            begin_packet(device, irp);
        }
    }
}

unsafe fn next_packet(device: *mut Device, least: u32) {
    unsafe {
        io::set_current(device, ptr::null_mut());
        let entry = remove(io::queue_of(device).cast(), least);
        if !entry.is_null() {
            begin_packet(device, Irp::of_queue_entry(entry.cast()));
        }
    }
}

pub(super) unsafe extern "win64" fn start_next_packet(device: *mut Device, _may_cancel: u8) {
    unsafe { next_packet(device, 0) };
}

pub(super) unsafe extern "win64" fn start_next_packet_by_key(
    device: *mut Device,
    _may_cancel: u8,
    key: u32,
) {
    unsafe { next_packet(device, key) };
}
