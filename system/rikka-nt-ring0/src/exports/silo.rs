use core::cell::Cell;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicI64, AtomicPtr, AtomicU64, Ordering};

use rikka_nt_executive::Tag;

use crate::io;
use crate::memory;
use crate::status::{INSUFFICIENT_RESOURCES, NOT_FOUND, SUCCESS};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Silo"));
const MOST: usize = u64::BITS as usize;
const ALREADY_THERE: u32 = 0xc000_0719;

type Create = unsafe extern "win64" fn(*mut u8) -> u32;
type Terminate = unsafe extern "win64" fn(*mut u8);
type Cleanup = unsafe extern "win64" fn(*mut u8);

#[repr(C)]
pub(super) struct Registration {
    version: u8,
    watches_host: u8,
    watches_existing: u8,
    reserved: [u8; 5],
    name: u64,
    create: Option<Create>,
    terminate: Option<Terminate>,
}

pub(super) struct Monitor {
    slot: u32,
    watches_host: bool,
    create: Option<Create>,
    terminate: Cell<Option<Terminate>>,
}

#[repr(C, align(16))]
struct Context {
    references: AtomicI64,
    cleanup: Option<Cleanup>,
}

static SLOTS: [AtomicPtr<u8>; MOST] = [const { AtomicPtr::new(ptr::null_mut()) }; MOST];
static TAKEN: AtomicU64 = AtomicU64::new(0);

fn take_slot() -> Option<u32> {
    let taken = TAKEN.try_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
        (taken != u64::MAX).then_some(taken | (taken + 1))
    });
    taken.ok().map(u64::trailing_ones)
}

fn give_back_slot(slot: u32) {
    TAKEN.fetch_and(!(1 << slot), Ordering::AcqRel);
}

pub(super) unsafe extern "win64" fn register(
    registration: *const Registration,
    to: *mut *mut Monitor,
) -> u32 {
    let Some(slot) = take_slot() else {
        return INSUFFICIENT_RESOURCES;
    };
    let Some(made) = memory::take(size_of::<Monitor>(), TAG) else {
        give_back_slot(slot);
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        let registration = &*registration;
        let made = made.cast::<Monitor>();
        made.write(Monitor {
            slot,
            watches_host: registration.watches_host != 0,
            create: registration.create,
            terminate: Cell::new(registration.terminate),
        });
        to.write(made.as_ptr());
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn start(monitor: *mut Monitor) -> u32 {
    unsafe {
        let monitor = &*monitor;
        let status = match monitor.create.filter(|_| monitor.watches_host) {
            Some(create) => create(ptr::null_mut()),
            None => SUCCESS,
        };
        if io::is_error(status) {
            monitor.terminate.set(None);
        }
        status
    }
}

pub(super) unsafe extern "win64" fn unregister(monitor: *mut Monitor) {
    unsafe {
        let Monitor {
            slot,
            watches_host,
            terminate,
            ..
        } = monitor.read();
        if let Some(terminate) = terminate.into_inner().filter(|_| watches_host) {
            terminate(ptr::null_mut());
        }
        let left = SLOTS[slot as usize].swap(ptr::null_mut(), Ordering::AcqRel);
        if !left.is_null() {
            dereference_context(left);
        }
        give_back_slot(slot);
        memory::give_back(NonNull::new_unchecked(monitor.cast()));
    }
}

pub(super) unsafe extern "win64" fn slot(monitor: *const Monitor) -> u32 {
    unsafe { (*monitor).slot }
}

unsafe fn context_of(object: *mut u8) -> *mut Context {
    unsafe { object.cast::<Context>().sub(1) }
}

pub(super) unsafe extern "win64" fn create_context(
    _silo: *mut u8,
    len: u32,
    _pool: u32,
    cleanup: Option<Cleanup>,
    to: *mut *mut u8,
) -> u32 {
    let whole = size_of::<Context>() + len as usize;
    let Some(made) = memory::take(whole, TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        made.write_bytes(0, whole);
        let made = made.cast::<Context>();
        made.write(Context {
            references: AtomicI64::new(1),
            cleanup,
        });
        to.write(made.add(1).cast().as_ptr());
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn reference_context(object: *mut u8) {
    unsafe {
        (*context_of(object))
            .references
            .fetch_add(1, Ordering::Relaxed)
    };
}

pub(super) unsafe extern "win64" fn dereference_context(object: *mut u8) {
    unsafe {
        let context = context_of(object);
        if (*context).references.fetch_sub(1, Ordering::AcqRel) == 1 {
            if let Some(cleanup) = (*context).cleanup {
                cleanup(object);
            }
            memory::give_back(NonNull::new_unchecked(context.cast()));
        }
    }
}

pub(super) unsafe extern "win64" fn insert_context(
    _silo: *mut u8,
    slot: u32,
    object: *mut u8,
) -> u32 {
    let place = &SLOTS[slot as usize % MOST];
    let empty = ptr::null_mut();
    let placed = place.compare_exchange(empty, object, Ordering::AcqRel, Ordering::Acquire);
    if placed.is_err() {
        return ALREADY_THERE;
    }
    unsafe { reference_context(object) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn get_context(
    _silo: *mut u8,
    slot: u32,
    to: *mut *mut u8,
) -> u32 {
    let found = SLOTS[slot as usize % MOST].load(Ordering::Acquire);
    if found.is_null() {
        return NOT_FOUND;
    }
    unsafe {
        reference_context(found);
        to.write(found);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn get_permanent_context(
    _silo: *mut u8,
    slot: u32,
    to: *mut *mut u8,
) -> u32 {
    let found = SLOTS[slot as usize % MOST].load(Ordering::Acquire);
    if found.is_null() {
        return NOT_FOUND;
    }
    unsafe { to.write(found) };
    SUCCESS
}

pub(super) unsafe extern "win64" fn remove_context(
    _silo: *mut u8,
    slot: u32,
    to: *mut *mut u8,
) -> u32 {
    let found = SLOTS[slot as usize % MOST].swap(ptr::null_mut(), Ordering::AcqRel);
    if found.is_null() {
        return NOT_FOUND;
    }
    unsafe {
        match to.as_mut() {
            Some(to) => *to = found,
            None => dereference_context(found),
        }
    }
    SUCCESS
}

pub(super) extern "win64" fn host() -> *mut u8 {
    ptr::null_mut()
}

pub(super) extern "win64" fn is_host(silo: *mut u8) -> u8 {
    silo.is_null().into()
}

pub(super) extern "win64" fn no_silo_of_job(_job: *mut u8, _silo: *mut *mut u8) -> u32 {
    NOT_FOUND
}

pub(super) extern "win64" fn console_id() -> u32 {
    const CONSOLE_SESSION: u32 = 1;
    CONSOLE_SESSION
}
