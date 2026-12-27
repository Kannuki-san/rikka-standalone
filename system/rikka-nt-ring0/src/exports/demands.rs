use core::mem::transmute;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_executive::Tag;

use crate::memory;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_PARAMETER, SUCCESS};

const TAG: Tag = Tag(u32::from_le_bytes(*b"PoRq"));
const KINDS: usize = 4;

pub(super) struct Demand {
    counts: [AtomicU32; KINDS],
}

pub(super) unsafe extern "win64" fn create(
    to: *mut *mut Demand,
    _device: *mut u8,
    _reason: *const u8,
) -> u32 {
    let Some(made) = memory::take(size_of::<Demand>(), TAG) else {
        return INSUFFICIENT_RESOURCES;
    };
    let made = made.cast::<Demand>();
    unsafe {
        made.write(Demand {
            counts: [const { AtomicU32::new(0) }; KINDS],
        });
        to.write(made.as_ptr());
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn set(demand: *const Demand, kind: u32) -> u32 {
    let Some(count) = unsafe { &(*demand).counts }.get(kind as usize) else {
        return INVALID_PARAMETER;
    };
    count.fetch_add(1, Ordering::Relaxed);
    SUCCESS
}

pub(super) unsafe extern "win64" fn clear(demand: *const Demand, kind: u32) -> u32 {
    let Some(count) = unsafe { &(*demand).counts }.get(kind as usize) else {
        return INVALID_PARAMETER;
    };
    let less = |count: u32| count.checked_sub(1);
    let changed = count.try_update(Ordering::Relaxed, Ordering::Relaxed, less);
    changed.map_or(INVALID_PARAMETER, |_| SUCCESS)
}

pub(super) unsafe extern "win64" fn delete(demand: *mut Demand) {
    if let Some(demand) = ptr::NonNull::new(demand) {
        unsafe { memory::give_back(demand.cast()) };
    }
}

static STATE: u8 = 0;

pub(super) extern "win64" fn register_state(_state: *mut u8, _flags: u32) -> *const u8 {
    &raw const STATE
}

type ModeRoutine = unsafe extern "win64" fn(u32, u64);

pub(super) unsafe extern "win64" fn want_mode(
    _version: u32,
    routine: u64,
    context: u64,
    to: *mut *const u8,
) -> u32 {
    const BALANCED: u32 = 2;
    if routine == 0 || to.is_null() {
        return INVALID_PARAMETER;
    }
    unsafe {
        to.write(&raw const STATE);
        let routine: ModeRoutine = transmute(routine);
        routine(BALANCED, context);
    }
    SUCCESS
}
