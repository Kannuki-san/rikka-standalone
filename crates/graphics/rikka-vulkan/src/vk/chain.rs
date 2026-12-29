use std::ffi::c_void;
use std::ptr::from_mut;

use super::{BaseOutStructure, StructureType};

/// A structure that says what it is in its first member and may be followed by
/// others.
///
/// # Safety
///
/// It must begin like [`BaseOutStructure`] and have a first member that is
/// always [`Self::STRUCTURE_TYPE`].
pub unsafe trait TaggedStructure {
    const STRUCTURE_TYPE: StructureType;
}

/// A structure that may be part of the chain of a `Root`.
///
/// # Safety
///
/// The specification must allow it in that chain.
pub unsafe trait Extends<Root>: TaggedStructure {}

/// Puts `next` and what already follows it in front of the chain at `head`.
pub(crate) unsafe fn prepend<T>(head: *const c_void, next: &mut T) -> *mut c_void {
    let first: *mut BaseOutStructure<'_> = from_mut(next).cast();
    let mut last = first;
    unsafe {
        while !(*last).p_next.is_null() {
            last = (*last).p_next;
        }
        (*last).p_next = head.cast_mut().cast();
    }
    first.cast()
}
