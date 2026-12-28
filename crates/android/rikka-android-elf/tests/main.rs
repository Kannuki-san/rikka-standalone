use std::fs;
use std::os::raw::{c_char, c_int, c_void};

use rikka_android_elf::{Error, Image, Library, Word};

const GATE: u32 = 0x1_0000;

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn library() -> Library {
    Library::new("vulkan.rikka.so", GATE)
        .function("open", 7)
        .function("close", 0x1234)
        .object(
            "HMI",
            vec![
                Word::Value(0x4857_4d54),
                Word::Text("vulkan".to_owned()),
                Word::Address("methods".to_owned()),
            ],
        )
        .object("methods", vec![Word::Address("close".to_owned())])
}

#[test]
fn written_library_is_what_dynamic_linkers_load() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vulkan.rikka.so");
    fs::write(&path, library().write().unwrap()).unwrap();
    let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let handle = unsafe { dlopen(name.as_ptr(), 2) };
    assert!(!handle.is_null());
    let find = |name: &std::ffi::CStr| {
        let found = unsafe { dlsym(handle, name.as_ptr()) };
        assert!(!found.is_null(), "{name:?}");
        found
    };
    let close = find(c"close");
    let methods = find(c"methods").cast::<*mut c_void>();
    let module = find(c"HMI").cast::<u64>();
    unsafe {
        assert_eq!(*methods, close);
        assert_eq!(*module, 0x4857_4d54);
        assert_eq!(*module.add(2), methods as u64);
        let text = std::ffi::CStr::from_ptr(*module.add(1) as *const c_char);
        assert_eq!(text, c"vulkan");
        let code = std::slice::from_raw_parts(close.cast::<u8>(), 13);
        assert_eq!(code, b"\x41\xbb\x34\x12\0\0\xff\x24\x25\0\0\x01\0");
    }
}

#[test]
fn written_library_is_read_back() {
    let bytes = library().write().unwrap();
    let image = Image::parse(&bytes).unwrap();
    assert_eq!(image.segments.len(), 3);
    assert_eq!(image.headers_address(), Some(64));
    assert!(image.segments[1].is_executable && !image.segments[1].is_writable);
    assert!(image.segments[2].is_writable && !image.segments[2].is_executable);
    assert!(image.len() >= bytes.len() as u64 / 4096 * 4096 - 4096);
}

#[test]
fn unknown_symbols_are_refused() {
    let library = Library::new("a.so", GATE).object("a", vec![Word::Address("b".to_owned())]);
    assert_eq!(library.write(), Err(Error::Symbol("b".to_owned())));
}

#[test]
fn foreign_images_are_refused() {
    let bytes = library().write().unwrap();
    let mut arm = bytes.clone();
    arm[18] = 183;
    assert_eq!(Image::parse(&arm), Err(Error::Machine(183)));
    let mut narrow = bytes.clone();
    narrow[4] = 1;
    assert_eq!(Image::parse(&narrow), Err(Error::Format));
    assert_eq!(Image::parse(&bytes[..100]), Err(Error::Truncated));
    assert_eq!(Image::parse(b"\x7fELF"), Err(Error::Truncated));
}

#[test]
fn zeroed_memory_begins_behind_file_pages() {
    let segment = rikka_android_elf::Segment {
        offset: 0x1a8,
        address: 0x21a8,
        file_len: 0x100,
        memory_len: 0x3000,
        is_readable: true,
        is_writable: true,
        is_executable: false,
    };
    assert_eq!(segment.file_pages(), 0x2000..0x3000);
    assert_eq!(segment.zero_pages(), 0x3000..0x6000);
}
