use std::ffi::c_void;

const NAME: &std::ffi::CStr = c"rikka-android-heap";

/// Takes the place of memory from the kernel's heaps, which programs of the host
/// may not use: files in memory, which others can map as well.
pub(crate) extern "C" fn allocate(_: *const c_void, _: *const c_void, len: usize) -> i32 {
    let file = unsafe { libc::memfd_create(NAME.as_ptr(), libc::MFD_CLOEXEC) };
    if file < 0 {
        return -last_error();
    }
    if unsafe { libc::ftruncate(file, len as libc::off_t) } != 0 {
        let error = last_error();
        unsafe { libc::close(file) };
        return -error;
    }
    file
}

fn last_error() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::ENOMEM)
}

pub(crate) extern "C" fn nothing() -> i32 {
    0
}
