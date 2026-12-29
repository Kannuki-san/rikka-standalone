use std::ptr::null_mut;

use crate::{Result, vk};

/// A count the driver reads and writes.
pub(crate) trait Count: Copy + Default {
    fn from_usize(count: usize) -> Self;

    fn to_usize(self) -> usize;
}

impl Count for u32 {
    fn from_usize(count: usize) -> Self {
        count as Self
    }

    fn to_usize(self) -> usize {
        self as usize
    }
}

impl Count for usize {
    fn from_usize(count: usize) -> Self {
        count
    }

    fn to_usize(self) -> usize {
        self
    }
}

/// Asks `call` how much there is and then for all of it, again when more came
/// up in between.
pub(crate) fn list<N: Count, T: Clone + Default>(
    mut call: impl FnMut(*mut N, *mut T) -> vk::Result,
) -> Result<Vec<T>> {
    loop {
        let len = list_len(&mut call)?;
        let mut found = vec![T::default(); len];
        let mut count = N::from_usize(len);
        match call(&raw mut count, found.as_mut_ptr()) {
            vk::Result::INCOMPLETE => {}
            result => {
                result.ok()?;
                found.truncate(count.to_usize());
                return Ok(found);
            }
        }
    }
}

pub(crate) fn list_len<N: Count, T>(
    mut call: impl FnMut(*mut N, *mut T) -> vk::Result,
) -> Result<usize> {
    let mut count = N::default();
    call(&raw mut count, null_mut()).ok()?;
    Ok(count.to_usize())
}

pub(crate) fn list_into<N: Count, T>(
    room: &mut [T],
    mut call: impl FnMut(*mut N, *mut T) -> vk::Result,
) -> Result<usize> {
    let mut count = N::from_usize(room.len());
    call(&raw mut count, room.as_mut_ptr()).ok()?;
    Ok(count.to_usize())
}

/// [`list`] for commands that cannot fail.
pub(crate) fn gather<N: Count, T: Clone + Default>(mut call: impl FnMut(*mut N, *mut T)) -> Vec<T> {
    let mut found = vec![T::default(); gather_len(&mut call)];
    let filled = gather_into(&mut found, call);
    found.truncate(filled);
    found
}

pub(crate) fn gather_len<N: Count, T>(mut call: impl FnMut(*mut N, *mut T)) -> usize {
    let mut count = N::default();
    call(&raw mut count, null_mut());
    count.to_usize()
}

pub(crate) fn gather_into<N: Count, T>(
    room: &mut [T],
    mut call: impl FnMut(*mut N, *mut T),
) -> usize {
    let mut count = N::from_usize(room.len());
    call(&raw mut count, room.as_mut_ptr());
    count.to_usize()
}
