use core::cell::UnsafeCell;
use core::mem::{offset_of, transmute};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::affinity::Affinity;
use super::runtime::BUG_CHECK_DATA;
use crate::io::{self, Device};
use crate::level::{self, Level, Spin};
use crate::list::ListEntry;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_HANDLE, SUCCESS};
use crate::{apic, exports, processor};

const MOST: usize = 64;

pub(super) struct Unmaskable {
    routine: AtomicU64,
    context: AtomicU64,
}

impl Unmaskable {
    const fn new() -> Self {
        Self {
            routine: AtomicU64::new(0),
            context: AtomicU64::new(0),
        }
    }
}

static UNMASKABLE: [Unmaskable; MOST] = [const { Unmaskable::new() }; MOST];
const IS_CLAIMED: u64 = 1;

pub(super) unsafe extern "win64" fn want_unmaskable(
    routine: u64,
    context: u64,
) -> *const Unmaskable {
    let claim = |wish: &&Unmaskable| {
        let routine = &wish.routine;
        let claimed = routine.compare_exchange(0, IS_CLAIMED, Ordering::AcqRel, Ordering::Acquire);
        claimed.is_ok()
    };
    let Some(wish) = UNMASKABLE.iter().find(claim) else {
        return ptr::null();
    };
    wish.context.store(context, Ordering::Release);
    wish.routine.store(routine, Ordering::Release);
    wish
}

pub(super) unsafe extern "win64" fn unwant_unmaskable(wish: *const Unmaskable) -> u32 {
    let known = UNMASKABLE.iter().find(|known| ptr::eq(*known, wish));
    let Some(known) = known.filter(|known| known.routine.load(Ordering::Acquire) != 0) else {
        return INVALID_HANDLE;
    };
    known.routine.store(0, Ordering::Release);
    SUCCESS
}

pub(crate) fn on_unmaskable() {
    type Routine = unsafe extern "win64" fn(u64, u8) -> u8;
    let mut is_handled = 0;
    for wish in &UNMASKABLE {
        let routine = wish.routine.load(Ordering::Acquire);
        if routine > IS_CLAIMED {
            let context = wish.context.load(Ordering::Acquire);
            let routine: Routine = unsafe { transmute(routine) };
            is_handled |= unsafe { routine(context, is_handled) };
        }
    }
}

pub(super) unsafe extern "win64" fn interrupt_unmaskably(affinity: *const Affinity) {
    let wanted = unsafe { Affinity::first_group(affinity) };
    for number in 0..processor::online() {
        if wanted & 1 << number != 0 {
            apic::interrupt_unmaskably(number);
        }
    }
}

type CrashRoutine = unsafe extern "win64" fn(*mut u8, u32);

#[repr(C)]
pub(super) struct CrashRecord {
    line: ListEntry,
    routine: Option<CrashRoutine>,
    buffer: *mut u8,
    len: u32,
    component: *const u8,
    checksum: u64,
    state: u8,
}

#[repr(C)]
pub(super) struct DumpRecord {
    line: ListEntry,
    routine: u64,
    component: *const u8,
    checksum: u64,
    reason: u32,
    state: u8,
}

const _: () = {
    assert!(offset_of!(CrashRecord, state) == 0x38);
    assert!(offset_of!(DumpRecord, state) == 0x2c);
};

mod record_state {
    pub(super) const EMPTY: u8 = 0;
    pub(super) const INSERTED: u8 = 1;
    pub(super) const STARTED: u8 = 2;
    pub(super) const FINISHED: u8 = 3;
}

struct Records(UnsafeCell<ListEntry>);

unsafe impl Send for Records {}

impl Records {
    const fn new() -> Self {
        Self(UnsafeCell::new(ListEntry::NONE))
    }

    fn head(&self) -> *mut ListEntry {
        let head = self.0.get();
        unsafe {
            if (*head).next.is_null() {
                ListEntry::begin(head);
            }
        }
        head
    }

    unsafe fn add(&self, line: *mut ListEntry, state: *mut u8) -> bool {
        unsafe {
            let is_free = *state == record_state::EMPTY;
            if is_free {
                ListEntry::insert_before((*self.head()).next, line);
                *state = record_state::INSERTED;
            }
            is_free
        }
    }

    unsafe fn remove(&self, line: *mut ListEntry, state: *mut u8) -> bool {
        unsafe {
            let is_there = *state == record_state::INSERTED;
            if is_there {
                ListEntry::remove(line);
                *state = record_state::EMPTY;
            }
            is_there
        }
    }
}

static CRASHES: Spin<Records> = Spin::new(Records::new());
static DUMPS: Spin<Records> = Spin::new(Records::new());

pub(crate) fn crash_callbacks() -> *const ListEntry {
    CRASHES.lock().head()
}

fn checksum(parts: [u64; 3], component: *const u8) -> u64 {
    parts.into_iter().fold(component as u64, u64::wrapping_add)
}

pub(super) unsafe extern "win64" fn want_crash(
    record: *mut CrashRecord,
    routine: CrashRoutine,
    buffer: *mut u8,
    len: u32,
    component: *const u8,
) -> u8 {
    let crashes = CRASHES.lock();
    unsafe {
        let is_added = crashes.add(&raw mut (*record).line, &raw mut (*record).state);
        if is_added {
            let parts = [routine as *const () as u64, buffer as u64, len.into()];
            (*record).routine = Some(routine);
            (*record).buffer = buffer;
            (*record).len = len;
            (*record).component = component;
            (*record).checksum = checksum(parts, component);
        }
        is_added.into()
    }
}

pub(super) unsafe extern "win64" fn unwant_crash(record: *mut CrashRecord) -> u8 {
    let crashes = CRASHES.lock();
    unsafe { crashes.remove(&raw mut (*record).line, &raw mut (*record).state) }.into()
}

pub(super) unsafe extern "win64" fn want_dump(
    record: *mut DumpRecord,
    routine: u64,
    reason: u32,
    component: *const u8,
) -> u8 {
    let dumps = DUMPS.lock();
    unsafe {
        let is_added = dumps.add(&raw mut (*record).line, &raw mut (*record).state);
        if is_added {
            (*record).routine = routine;
            (*record).component = component;
            (*record).reason = reason;
            (*record).checksum = checksum([routine, reason.into(), 0], component);
        }
        is_added.into()
    }
}

pub(super) unsafe extern "win64" fn unwant_dump(record: *mut DumpRecord) -> u8 {
    let dumps = DUMPS.lock();
    unsafe { dumps.remove(&raw mut (*record).line, &raw mut (*record).state) }.into()
}

pub(crate) fn tell_of_crash(code: u64, parameters: [u64; 4]) {
    const HIGHEST: Level = 15;
    static HAS_CRASHED: AtomicBool = AtomicBool::new(false);
    if HAS_CRASHED.swap(true, Ordering::AcqRel) {
        return;
    }
    let told = [code].into_iter().chain(parameters);
    for (place, value) in BUG_CHECK_DATA.iter().zip(told) {
        place.store(value, Ordering::Release);
    }
    level::raise(HIGHEST);
    unsafe {
        for line in ListEntry::iterate(CRASHES.unlocked().head()) {
            let record = line.cast::<CrashRecord>();
            (*record).state = record_state::STARTED;
            if let Some(routine) = (*record).routine {
                routine((*record).buffer, (*record).len);
            }
            (*record).state = record_state::FINISHED;
        }
    }
}

#[repr(C)]
pub(super) struct ProcessorChange {
    state: u32,
    number: u32,
    status: u32,
    place: [u8; 4],
}

type ChangeRoutine = unsafe extern "win64" fn(u64, *mut ProcessorChange, *mut u32);

pub(super) unsafe extern "win64" fn want_processor_changes(
    routine: ChangeRoutine,
    context: u64,
    flags: u32,
) -> *const u32 {
    const TELLS_OF_EXISTING: u32 = 1;
    const BEGINS: u32 = 0;
    const IS_COMPLETE: u32 = 1;
    static REGISTRATION: u32 = 1;
    let states = if flags & TELLS_OF_EXISTING != 0 {
        &[BEGINS, IS_COMPLETE][..]
    } else {
        &[]
    };
    for &state in states {
        for number in 0..processor::online() {
            let mut change = ProcessorChange {
                state,
                number,
                status: SUCCESS,
                place: [0, 0, number as u8, 0],
            };
            let mut status = SUCCESS;
            unsafe { routine(context, &raw mut change, &raw mut status) };
            if io::is_error(status) {
                return ptr::null();
            }
        }
    }
    &raw const REGISTRATION
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EndWish {
    device: u64,
    comes_last: bool,
}

static END_WISHES: Spin<[Option<EndWish>; MOST]> = Spin::new([None; MOST]);

fn want_end_of(device: *mut Device, comes_last: bool) -> u32 {
    {
        let mut wishes = END_WISHES.lock();
        let Some(free) = wishes.iter_mut().find(|wish| wish.is_none()) else {
            return INSUFFICIENT_RESOURCES;
        };
        *free = Some(EndWish {
            device: device as u64,
            comes_last,
        });
    }
    exports::tell_wanted();
    SUCCESS
}

pub(super) unsafe extern "win64" fn want_end(device: *mut Device) -> u32 {
    want_end_of(device, false)
}

pub(super) unsafe extern "win64" fn want_last_end(device: *mut Device) -> u32 {
    want_end_of(device, true)
}

pub(super) unsafe extern "win64" fn unwant_end(device: *mut Device) {
    for wish in END_WISHES.lock().iter_mut() {
        if wish.is_some_and(|wish| wish.device == device as u64) {
            *wish = None;
        }
    }
    exports::tell_wanted();
}

pub(super) fn is_end_wanted() -> bool {
    END_WISHES.lock().iter().any(Option::is_some)
}

pub(super) fn tell_of_end() {
    let wishes = core::mem::replace(&mut *END_WISHES.lock(), [None; MOST]);
    for comes_last in [false, true] {
        let told = wishes.iter().rev().flatten();
        for wish in told.filter(|wish| wish.comes_last == comes_last) {
            let _ = unsafe { io::tell_of_shutdown(wish.device as *mut Device) };
        }
    }
}
