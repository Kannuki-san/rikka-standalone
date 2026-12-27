use core::sync::atomic::{AtomicU64, Ordering};

use crate::driver::Driver;
use crate::exports;
use crate::status::NOT_FOUND;
use rikka_nt_ring0_abi::SECTION_MAJOR;
use rikka_nt_ring0_abi::wanted_file::MAJOR_SHIFT;
use rikka_nt_ring0_abi::wanted_file::SECTIONS;

const LAST_MAJOR: u8 = 27;

pub(super) static REGISTRAR: AtomicU64 = AtomicU64::new(0);
static MAJORS: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
pub(super) struct Registration {
    len: u16,
    version: u16,
    flags: u32,
    contexts: *const u8,
    operations: *const Operation,
}

#[repr(C)]
struct Operation {
    major: u8,
    flags: u32,
    before: u64,
    after: u64,
    reserved: u64,
}

type Register = unsafe extern "win64" fn(*mut Driver, *const Registration, *mut *mut u8) -> u32;

unsafe fn majors_of(registration: *const Registration) -> u64 {
    const END: u8 = 0x80;
    const SECTION: u8 = SECTION_MAJOR as u8;
    let mut majors = 0;
    unsafe {
        let mut operation = (*registration).operations;
        while !operation.is_null() && (*operation).major != END {
            majors |= match (*operation).major {
                SECTION => SECTIONS,
                major @ 0..=LAST_MAJOR => 1 << major,
                _ => 0,
            };
            operation = operation.add(1);
        }
    }
    majors
}

pub(super) unsafe extern "win64" fn register(
    driver: *mut Driver,
    registration: *const Registration,
    to: *mut *mut u8,
) -> u32 {
    let registrar = REGISTRAR.load(Ordering::Acquire);
    if registrar == 0 {
        return NOT_FOUND;
    }
    unsafe {
        MAJORS.fetch_or(majors_of(registration), Ordering::AcqRel);
        exports::tell_wanted();
        let registrar: Register = core::mem::transmute(registrar);
        registrar(driver, registration, to)
    }
}

pub(super) fn wanted() -> u64 {
    let majors = MAJORS.load(Ordering::Acquire);
    (majors & !SECTIONS) << MAJOR_SHIFT | majors & SECTIONS
}
