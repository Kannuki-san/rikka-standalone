#![allow(
    clippy::missing_transmute_annotations,
    clippy::needless_pass_by_value,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::unit_arg,
    clippy::unnecessary_cast
)]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::mem::transmute;
use std::ptr::{from_ref, null, null_mut};

use crate::vk::{self, *};
use crate::{Result, listing};

/// The pointer for a slice that may be left out.
fn optional<T>(slice: &[T]) -> *const T {
    match slice.is_empty() {
        true => null(),
        false => slice.as_ptr(),
    }
}

fn any_of(
    find: &mut impl FnMut(&'static CStr) -> *const c_void,
    names: &[&'static CStr],
) -> *const c_void {
    let mut found = names.iter().copied().map(find);
    found.find(|found| !found.is_null()).unwrap_or(null())
}

fn not_loaded(name: &str) -> ! {
    panic!("{name} was called without the extension or feature that offers it")
}

include!(concat!(env!("OUT_DIR"), "/commands.rs"));
