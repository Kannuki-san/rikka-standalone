use core::mem::size_of;
use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;

use super::executive::{self, BareItem};
use super::object::bring_of;
use super::system::invoke;
use crate::dispatcher;
use crate::exports::SystemCallNumber;
use crate::exports::zw;
use crate::level::Spin;
use crate::list;
use crate::status::{INSUFFICIENT_RESOURCES, PENDING};
use crate::{memory, object, thread};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Wtch"));
const PRIORITY: i8 = 8;

#[derive(Clone, Copy)]
struct Watch {
    service: SystemCallNumber,
    subject: u64,
    event: *mut u8,
    item: *mut BareItem,
    queue: u64,
    block: *mut [u64; 2],
    more: [u64; 4],
}

impl Watch {
    unsafe fn ask(&self, block: *mut [u64; 2]) -> u32 {
        const IS_SYNCHRONOUS: u64 = 0;
        let [first, second, third, fourth] = self.more;
        let told = block as u64;
        let subject = self.subject;
        let given = [
            subject,
            0,
            0,
            0,
            told,
            first,
            second,
            third,
            fourth,
            IS_SYNCHRONOUS,
        ];
        invoke(self.service, &given)
    }
}

const KEYS: SystemCallNumber = zw!("ZwNotifyChangeKey");
const FOLDERS: SystemCallNumber = zw!("ZwNotifyChangeDirectoryFile");

struct Running {
    next: *mut Running,
    watch: Watch,
    is_over: bool,
}

struct AllRunning(*mut Running);

unsafe impl Send for AllRunning {}

static RUNNING: Spin<AllRunning> = Spin::new(AllRunning(ptr::null_mut()));

impl Watch {
    unsafe fn finish(&self, block: [u64; 2]) {
        unsafe {
            if let Some(to) = self.block.as_mut() {
                *to = block;
            }
            if let Some(event) = NonNull::new(self.event) {
                dispatcher::set_signal(event.as_ptr().cast(), 1);
                object::dereference(event);
            }
            if !self.item.is_null() {
                executive::queue_bare_item(self.item, self.queue as u32);
            }
        }
    }
}

pub(super) fn end_of(subject: u64) {
    const CLEANUP: u64 = 0x10b;
    loop {
        let found = {
            let running = RUNNING.lock();
            let mut at = running.0;
            loop {
                let Some(known) = (unsafe { at.as_mut() }) else {
                    return;
                };
                if !known.is_over && known.watch.subject == subject {
                    known.is_over = true;
                    break known.watch;
                }
                at = known.next;
            }
        };
        unsafe { found.finish([CLEANUP, 0]) };
    }
}

unsafe fn leave(place: *mut Running) -> bool {
    let mut running = RUNNING.lock();
    unsafe {
        list::unlink(&raw mut running.0, place, |known| &raw mut (*known).next);
        !(*place).is_over
    }
}

unsafe extern "win64" fn wait(place: *mut u8) {
    unsafe {
        let running = place.cast::<Running>();
        let watch = (*running).watch;
        let mut block = [0_u64; 2];
        let status = watch.ask(&raw mut block);
        if leave(running) {
            watch.finish([status.into(), block[1]]);
        }
        memory::give_back(NonNull::new_unchecked(place));
    }
}

unsafe fn begin(watch: Watch) -> u32 {
    let Some(made) = memory::take(size_of::<Running>(), TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        let place = made.cast::<Running>();
        {
            let mut running = RUNNING.lock();
            place.write(Running {
                next: running.0,
                watch,
                is_over: false,
            });
            running.0 = place.as_ptr();
        }
        match thread::create(wait, made.as_ptr(), PRIORITY) {
            Some(thread) => {
                object::dereference(thread.cast());
                PENDING
            }
            None => {
                leave(place.as_ptr());
                memory::give_back(made);
                INSUFFICIENT_RESOURCES
            }
        }
    }
}

unsafe fn event_of(handle: u64) -> Result<*mut u8, u32> {
    if handle == 0 {
        return Ok(ptr::null_mut());
    }
    unsafe { bring_of(handle, &object::EVENT) }.map(NonNull::as_ptr)
}

pub(super) unsafe extern "win64" fn keys(
    key: u64,
    event: u64,
    item: *mut BareItem,
    queue: u64,
    block: *mut [u64; 2],
    filter: u32,
    watches_below: u8,
    buffer: u64,
    len: u32,
    is_asynchronous: u8,
) -> u32 {
    unsafe {
        let event = match event_of(event) {
            Ok(event) => event,
            Err(status) => return status,
        };
        let watch = Watch {
            service: KEYS,
            subject: key,
            event,
            item,
            queue,
            block,
            more: [filter.into(), watches_below.into(), buffer, len.into()],
        };
        if is_asynchronous == 0 {
            return watch.ask(block);
        }
        begin(watch)
    }
}

pub(super) unsafe extern "win64" fn folders(
    folder: u64,
    event: u64,
    item: *mut BareItem,
    queue: u64,
    block: *mut [u64; 2],
    buffer: u64,
    len: u32,
    filter: u32,
    watches_below: u8,
) -> u32 {
    unsafe {
        let event = match event_of(event) {
            Ok(event) => event,
            Err(status) => return status,
        };
        begin(Watch {
            service: FOLDERS,
            subject: folder,
            event,
            item,
            queue,
            block,
            more: [buffer, len.into(), filter.into(), watches_below.into()],
        })
    }
}
