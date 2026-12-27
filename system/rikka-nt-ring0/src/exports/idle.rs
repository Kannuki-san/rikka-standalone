use core::mem::transmute;
use core::ptr::NonNull;

use rikka_nt_executive::Tag;

use crate::io::Device;
use crate::memory;
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_PARAMETER, SUCCESS};

const TAG: Tag = Tag(u32::from_le_bytes(*b"PoFx"));
const FIRST_VERSION: u32 = 1;

#[derive(Clone, Copy)]
#[repr(C)]
struct Routines {
    active: u64,
    idle: u64,
    idle_state: u64,
    required: u64,
    not_required: u64,
    control: u64,
}

pub(super) struct Managed {
    routines: Routines,
    context: u64,
    count: u32,
}

type OfComponent = unsafe extern "win64" fn(u64, u32);
type OfDevice = unsafe extern "win64" fn(u64);

pub(super) unsafe extern "win64" fn register(
    _device: *mut Device,
    described: *const u8,
    to: *mut *mut Managed,
) -> u32 {
    const VERSIONS: [(usize, usize, usize); 3] =
        [(0x08, 0x38, 0x04), (0x10, 0x40, 0x48), (0x10, 0x58, 0x60)];
    unsafe {
        let version = described.cast::<u32>().read();
        let place = version.checked_sub(FIRST_VERSION);
        let Some(&(routines, context, count)) =
            place.and_then(|place| VERSIONS.get(place as usize))
        else {
            return INVALID_PARAMETER;
        };
        let Some(made) = memory::take(size_of::<Managed>(), TAG) else {
            return INSUFFICIENT_RESOURCES;
        };
        let managed = made.cast::<Managed>().as_ptr();
        managed.write(Managed {
            routines: described.add(routines).cast::<Routines>().read(),
            context: described.add(context).cast::<u64>().read(),
            count: described.add(count).cast::<u32>().read(),
        });
        to.write(managed);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn unregister(managed: *mut Managed) {
    if let Some(managed) = NonNull::new(managed) {
        unsafe { memory::give_back(managed.cast()) };
    }
}

pub(super) unsafe extern "win64" fn start(managed: *const Managed) {
    unsafe { need(managed) };
    for component in 0..unsafe { (*managed).count } {
        unsafe { activate(managed, component, 0) };
    }
}

pub(super) unsafe extern "win64" fn activate(managed: *const Managed, component: u32, _flags: u32) {
    unsafe {
        let Managed {
            routines, context, ..
        } = managed.read();
        if routines.active != 0 {
            let routine: OfComponent = transmute(routines.active);
            routine(context, component);
        }
    }
}

pub(super) unsafe extern "win64" fn idle(managed: *const Managed, component: u32, _flags: u32) {
    unsafe {
        let Managed {
            routines, context, ..
        } = managed.read();
        if routines.idle != 0 {
            let routine: OfComponent = transmute(routines.idle);
            routine(context, component);
        }
    }
}

unsafe fn need(managed: *const Managed) {
    unsafe {
        let Managed {
            routines, context, ..
        } = managed.read();
        if routines.required != 0 {
            let routine: OfDevice = transmute(routines.required);
            routine(context);
        }
    }
}
