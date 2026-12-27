use core::mem::MaybeUninit;
use core::ptr::{self, NonNull};

use super::object::bring_of;
use super::process as processes;
use super::system::invoke;
use crate::exports::zw;
use crate::io::FileObject;
use crate::mdl::{self, Mdl};
use crate::process::Process;
use crate::status::{INVALID_PARAMETER, SUCCESS};
use crate::{foreign, object};

const THIS_PROCESS: u64 = u64::MAX;

pub(super) unsafe extern "win64" fn create(
    to: *mut *mut u8,
    access: u32,
    attributes: u64,
    len: u64,
    protection: u32,
    kind: u32,
    file: u64,
    file_object: *mut FileObject,
) -> u32 {
    unsafe {
        let own = file_object.as_mut().map(|file| FileObject::handle(file));
        let file = match own {
            Some(Some(handle)) => handle,
            Some(None) => return INVALID_PARAMETER,
            None => file,
        };
        let mut handle = 0_u64;
        let place = (&raw mut handle) as u64;
        let (access, protection, kind) = (access.into(), protection.into(), kind.into());
        let given = [place, access, attributes, len, protection, kind, file];
        let status = invoke(zw!("ZwCreateSection"), &given);
        if status != SUCCESS {
            return status;
        }
        let found = bring_of(handle, &object::SECTION);
        invoke(zw!("ZwClose"), &[handle]);
        match found {
            Ok(found) => {
                to.write(found.as_ptr());
                SUCCESS
            }
            Err(status) => status,
        }
    }
}

unsafe fn inside<T>(process: *mut Process, job: impl FnOnce() -> T) -> T {
    unsafe {
        let mut kept = MaybeUninit::zeroed();
        processes::attach(process, kept.as_mut_ptr());
        let done = job();
        processes::detach(kept.as_mut_ptr());
        done
    }
}

pub(super) unsafe extern "win64" fn map(
    section: NonNull<u8>,
    process: *mut Process,
    base: *mut u64,
    zero_bits: u64,
    committed: u64,
    offset: *mut u64,
    len: *mut u64,
    inheritance: u32,
    kind: u32,
    protection: u32,
) -> u32 {
    unsafe {
        if !object::is(section, &object::SECTION) {
            return INVALID_PARAMETER;
        }
        let given = [
            foreign::handle(section),
            THIS_PROCESS,
            base as u64,
            zero_bits,
            committed,
            offset as u64,
            len as u64,
            inheritance.into(),
            kind.into(),
            protection.into(),
        ];
        inside(process, || invoke(zw!("ZwMapViewOfSection"), &given))
    }
}

pub(super) unsafe extern "win64" fn unmap(process: *mut Process, base: u64) -> u32 {
    unsafe {
        inside(process, || {
            invoke(zw!("ZwUnmapViewOfSection"), &[THIS_PROCESS, base])
        })
    }
}

pub(super) unsafe extern "win64" fn secure(address: u64, len: usize, access: u32) -> *mut Mdl {
    const MAY_ONLY_BE_READ: u32 = 2;
    let Ok(count) = u32::try_from(len) else {
        return ptr::null_mut();
    };
    let Some(pages) = mdl::allocate(address, count) else {
        return ptr::null_mut();
    };
    unsafe {
        if mdl::lock(pages, access != MAY_ONLY_BE_READ).is_err() {
            mdl::free(pages);
            return ptr::null_mut();
        }
    }
    pages
}

pub(super) unsafe extern "win64" fn unsecure(pages: *mut Mdl) {
    unsafe {
        mdl::unlock(pages);
        mdl::free(pages);
    }
}
