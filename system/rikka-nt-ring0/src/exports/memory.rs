use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;
use rikka_nt_ring0_abi::{MEMORY_BASE, PAGE_LEN, Service};

use crate::mdl::{self, Mdl};
use crate::space::{self, Rights};
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_PARAMETER, SUCCESS};
use crate::{exception, foreign, machine, memory, object, user};

const TAG: Tag = Tag(u32::from_le_bytes(*b"MmEx"));
const PARTIAL_COPY: u32 = 0x8000_000d;
const EVERYWHERE: u64 = u64::MAX;

pub(super) unsafe extern "win64" fn is_there(address: u64) -> u8 {
    space::physical(address).is_some().into()
}

pub(super) unsafe extern "win64" fn physical_of(address: u64) -> u64 {
    space::physical(address).map_or(0, |(physical, _)| physical)
}

pub(super) unsafe extern "win64" fn address_of(physical: u64) -> u64 {
    if physical / PAGE_LEN < space::frame_count() {
        MEMORY_BASE + physical
    } else {
        0
    }
}

pub(super) unsafe extern "win64" fn allocate_contiguous(len: usize, highest: u64) -> *mut u8 {
    unsafe { allocate_contiguous_within(len, 0, highest, 0, 0) }
}

pub(super) unsafe extern "win64" fn allocate_contiguous_within(
    len: usize,
    lowest: u64,
    highest: u64,
    boundary: u64,
    _cache: u32,
) -> *mut u8 {
    let count = len.div_ceil(PAGE_LEN as usize);
    let step = if boundary == 0 {
        1
    } else {
        count.next_power_of_two()
    };
    let within = lowest..highest.saturating_add(1);
    space::take_frames(count, step, within).map_or(ptr::null_mut(), space::place_of)
}

pub(super) unsafe extern "win64" fn free_contiguous(address: u64) {
    space::give_back_frames(address - MEMORY_BASE);
}

pub(super) unsafe extern "win64" fn free_contiguous_part(address: u64, _len: usize, _cache: u32) {
    unsafe { free_contiguous(address) };
}

pub(super) unsafe extern "win64" fn map_device(physical: u64, len: usize, _cache: u32) -> *mut u8 {
    let end = physical.saturating_add(len as u64).div_ceil(PAGE_LEN);
    if end > space::frame_count() {
        return ptr::null_mut();
    }
    let first = physical & !(PAGE_LEN - 1);
    let count = (end - physical / PAGE_LEN) as usize;
    let frames = (0..count).map(|index| first + index as u64 * PAGE_LEN);
    let mapped = space::map_frames(frames, Rights::DATA);
    mapped.map_or(ptr::null_mut(), |address| {
        (address + physical % PAGE_LEN) as *mut u8
    })
}

pub(super) unsafe extern "win64" fn unmap_device(address: u64, _len: usize) {
    space::unmap_frames(address & !(PAGE_LEN - 1));
}

pub(super) unsafe extern "win64" fn copy(
    to: *mut u8,
    from: u64,
    len: usize,
    flags: u32,
    copied: *mut usize,
) -> u32 {
    const IS_PHYSICAL: u32 = 1;
    const IS_VIRTUAL: u32 = 2;
    let from = match flags {
        IS_PHYSICAL => {
            let end = from.saturating_add(len as u64).div_ceil(PAGE_LEN);
            if end > space::frame_count() {
                unsafe { copied.write(0) };
                return PARTIAL_COPY;
            }
            MEMORY_BASE + from
        }
        IS_VIRTUAL => from,
        _ => return INVALID_PARAMETER,
    };
    let mut done = 0;
    while done < len {
        let at = from + done as u64;
        let part = (len - done).min((PAGE_LEN - at % PAGE_LEN) as usize);
        let is_there = at <= user::HIGHEST_ADDRESS || space::physical(at).is_some();
        if !is_there || !unsafe { exception::copy_safely(to.add(done), at as *const u8, part) } {
            break;
        }
        done += part;
    }
    unsafe { copied.write(done) };
    if done == len { SUCCESS } else { PARTIAL_COPY }
}

pub(super) unsafe extern "win64" fn ranges() -> *mut [u64; 2] {
    let len = 2 * size_of::<[u64; 2]>();
    let Some(made) = memory::take(len, TAG) else {
        return ptr::null_mut();
    };
    let made = made.cast::<[u64; 2]>();
    unsafe {
        made.write([0, space::frame_count() * PAGE_LEN]);
        made.add(1).write([0, 0]);
    }
    made.as_ptr()
}

pub(super) unsafe extern "win64" fn allocate_pages(
    low: u64,
    high: u64,
    _skip: u64,
    len: usize,
) -> *mut Mdl {
    let within = low..high.saturating_add(1);
    mdl::of_new_pages(len, within, false).unwrap_or(ptr::null_mut())
}

pub(super) unsafe extern "win64" fn allocate_pages_extended(
    low: u64,
    high: u64,
    _skip: u64,
    len: usize,
    _cache: u32,
    flags: u32,
) -> *mut Mdl {
    const IS_WHOLE: u32 = 4;
    let within = low..high.saturating_add(1);
    mdl::of_new_pages(len, within, flags & IS_WHOLE != 0).unwrap_or(ptr::null_mut())
}

pub(super) unsafe extern "win64" fn allocate_node_pages(
    low: u64,
    high: u64,
    skip: u64,
    len: usize,
    cache: u32,
    _node: u32,
    flags: u32,
) -> *mut Mdl {
    unsafe { allocate_pages_extended(low, high, skip, len, cache, flags) }
}

pub(super) unsafe extern "win64" fn free_pages(mdl: *mut Mdl) {
    unsafe { mdl::free_pages(mdl) };
}

pub(super) unsafe extern "win64" fn reserve(len: usize, _tag: u32) -> *mut u8 {
    let pages = len.div_ceil(PAGE_LEN as usize);
    space::take(pages, Rights::DATA).map_or(ptr::null_mut(), NonNull::as_ptr)
}

pub(super) unsafe extern "win64" fn give_back_reserved(address: *mut u8, _tag: u32) {
    if let Some(address) = NonNull::new(address) {
        space::give_back(address);
    }
}

pub(super) unsafe extern "win64" fn allocate_uncached(len: usize) -> *mut u8 {
    unsafe { allocate_contiguous(len, EVERYWHERE) }
}

pub(super) unsafe extern "win64" fn free_uncached(address: u64, _len: usize) {
    unsafe { free_contiguous(address) };
}

fn rights_of(protection: u32) -> Rights {
    const WRITES: u32 = 0x04 | 0x08 | 0x40 | 0x80;
    const EXECUTES: u32 = 0x10 | 0x20 | 0x40 | 0x80;
    Rights {
        writes: protection & WRITES != 0,
        executes: protection & EXECUTES != 0,
    }
}

pub(super) unsafe extern "win64" fn protect_mapping(mdl: *mut Mdl, protection: u32) -> u32 {
    let address = unsafe { Mdl::mapped(mdl) };
    let pages = (address % PAGE_LEN + u64::from(unsafe { (*mdl).count })).div_ceil(PAGE_LEN);
    let first = address & !(PAGE_LEN - 1);
    if space::protect(first, pages as usize, rights_of(protection)) {
        SUCCESS
    } else {
        INVALID_PARAMETER
    }
}

pub(super) unsafe extern "win64" fn protect_driver(address: u64, len: u32, protection: u32) -> u32 {
    let first = address & !(PAGE_LEN - 1);
    let pages = (address % PAGE_LEN + u64::from(len)).div_ceil(PAGE_LEN) as usize;
    if space::protect(first, pages, rights_of(protection)) {
        SUCCESS
    } else {
        INVALID_PARAMETER
    }
}

pub(super) unsafe extern "win64" fn map_view(
    section: NonNull<u8>,
    to: *mut *mut u8,
    len: *mut usize,
) -> u32 {
    unsafe { map_view_from(section, to, len, ptr::null_mut(), 0) }
}

pub(super) unsafe extern "win64" fn map_view_from(
    section: NonNull<u8>,
    to: *mut *mut u8,
    len: *mut usize,
    start: *mut u64,
    _flags: u32,
) -> u32 {
    const GRANULARITY: u64 = 0x1_0000;
    let start = unsafe { start.as_mut() }.map_or(0, |start| {
        *start &= !(GRANULARITY - 1);
        *start
    });
    if !unsafe { object::is(section, &object::SECTION) } {
        return INVALID_PARAMETER;
    }
    let mut size = unsafe { len.read() } as u64;
    let handle = unsafe { foreign::handle(section) };
    let given = [handle, (&raw mut size) as u64, start];
    let first = match machine::serve_waiting(Service::ShareSection, given) {
        Ok(first) => first,
        Err(status) => return status,
    };
    let count = (size as usize).div_ceil(PAGE_LEN as usize);
    let frames = (0..count).map(|index| first + index as u64 * PAGE_LEN);
    let Some(mapped) = space::map_frames(frames, Rights::DATA) else {
        let _ = machine::serve_waiting(Service::UnshareSection, [first, 0, 0]);
        return INSUFFICIENT_RESOURCES;
    };
    unsafe {
        to.write(mapped as *mut u8);
        len.write(size as usize);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn unmap_view(address: u64) -> u32 {
    let Some((first, _)) = space::physical(address) else {
        return INVALID_PARAMETER;
    };
    space::unmap_frames(address);
    let done = machine::serve_waiting(Service::UnshareSection, [first, 0, 0]);
    done.err().unwrap_or(SUCCESS)
}

pub(crate) fn address_limits() -> [u64; 3] {
    let limits = [
        &raw const HIGHEST_USER_ADDRESS,
        &raw const SYSTEM_RANGE_START,
        &raw const USER_PROBE_ADDRESS,
    ];
    limits.map(|limit| limit as u64)
}

pub(super) static HIGHEST_USER_ADDRESS: u64 = user::HIGHEST_ADDRESS;
pub(super) static USER_PROBE_ADDRESS: u64 = 0x7fff_ffff_0000;
pub(super) static SYSTEM_RANGE_START: u64 = 0xffff_8000_0000_0000;
pub(super) static BAD_POINTER: u64 = 0xffff_ffff_dead_0000;
