use core::ptr::{self, NonNull};

use rikka_nt_executive::Tag;

use crate::memory;
use crate::panic::stop;

const LEAVES_CONTENTS: u64 = 2;
const RAISES: u64 = 0x20;
const NO_TAG: u32 = u32::from_le_bytes(*b"None");

const BAD_POOL_CALLER: u64 = 0xc2;
const FREES_WHAT_IS_NOT_IN_USE: u64 = 7;
const MUST_SUCCEED: u64 = 0x41;

pub(super) unsafe extern "win64" fn allocate(flags: u64, len: usize, tag: u32) -> *mut u8 {
    let Some(block) = memory::take(len, Tag(tag)) else {
        if flags & RAISES != 0 {
            stop(BAD_POOL_CALLER, [MUST_SUCCEED, len as u64, 0, tag.into()]);
        }
        return ptr::null_mut();
    };
    if flags & LEAVES_CONTENTS == 0 {
        unsafe { block.as_ptr().write_bytes(0, len) };
    }
    block.as_ptr()
}

pub(super) unsafe extern "win64" fn allocate_tagged(_kind: u32, len: usize, tag: u32) -> *mut u8 {
    memory::take(len, Tag(tag)).map_or(ptr::null_mut(), NonNull::as_ptr)
}

pub(super) unsafe extern "win64" fn allocate_untagged(kind: u32, len: usize) -> *mut u8 {
    unsafe { allocate_tagged(kind, len, NO_TAG) }
}

pub(super) unsafe extern "win64" fn free(block: *mut u8) {
    unsafe { free_tagged(block, 0) };
}

pub(super) unsafe extern "win64" fn free_tagged(block: *mut u8, tag: u32) {
    let is_given_back =
        NonNull::new(block).is_some_and(|block| unsafe { memory::give_back(block) });
    if !is_given_back {
        let parameters = [FREES_WHAT_IS_NOT_IN_USE, tag.into(), 0, block as u64];
        stop(BAD_POOL_CALLER, parameters);
    }
}

pub(super) unsafe extern "win64" fn allocate_with_parameters(
    flags: u64,
    len: usize,
    tag: u32,
    _parameters: *const u8,
    _count: u32,
) -> *mut u8 {
    unsafe { allocate(flags, len, tag) }
}
