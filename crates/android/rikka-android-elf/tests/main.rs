use std::fs;
use std::os::raw::{c_char, c_int, c_void};

use rikka_android_elf::{
    Door, Error, Export, ExportKind, Image, Library, Machine, Word, interface,
};

const GATE: u32 = 0x1_0000;

unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn library() -> Library {
    Library::new("vulkan.rikka.so", Door::Gate(GATE))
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
    let image = Image::parse(&bytes, Machine::X86_64).unwrap();
    assert_eq!(image.segments.len(), 3);
    assert_eq!(image.headers_address(), Some(64));
    assert!(image.segments[1].is_executable && !image.segments[1].is_writable);
    assert!(image.segments[2].is_writable && !image.segments[2].is_executable);
    assert!(image.len() >= bytes.len() as u64 / 4096 * 4096 - 4096);
}

#[test]
fn unknown_symbols_are_refused() {
    let library =
        Library::new("a.so", Door::Gate(GATE)).object("a", vec![Word::Address("b".to_owned())]);
    assert_eq!(library.write(), Err(Error::Symbol("b".to_owned())));
}

#[test]
fn foreign_images_are_refused() {
    let bytes = library().write().unwrap();
    let mut arm = bytes.clone();
    arm[18] = 183;
    assert_eq!(
        Image::parse(&arm, Machine::X86_64),
        Err(Error::Machine(183))
    );
    let mut narrow = bytes.clone();
    narrow[4] = 1;
    assert_eq!(Image::parse(&narrow, Machine::X86_64), Err(Error::Format));
    assert_eq!(
        Image::parse(&bytes[..100], Machine::X86_64),
        Err(Error::Truncated)
    );
    assert_eq!(
        Image::parse(b"\x7fELF", Machine::X86_64),
        Err(Error::Truncated)
    );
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

#[test]
fn interface_of_a_file_is_read() {
    let library = library()
        .needs("libc.so")
        .object("import", vec![Word::Import("puts".to_owned())]);
    let interface = interface(&library.write().unwrap()).unwrap();
    assert_eq!(interface.needs, ["libc.so"]);
    let export = |name: &str, kind, len| Export {
        name: name.to_owned(),
        kind,
        len,
    };
    assert_eq!(
        interface.exports,
        [
            export("open", ExportKind::Function, 16),
            export("close", ExportKind::Function, 16),
            export("HMI", ExportKind::Object, 24),
            export("methods", ExportKind::Object, 8),
            export("import", ExportKind::Object, 8),
        ]
    );
}

#[test]
fn addresses_of_other_libraries_are_filled_in() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("import.so");
    let library = Library::new("import.so", Door::Gate(GATE))
        .needs("libc.so.6")
        .object("imports", vec![Word::Import("dlopen".to_owned())]);
    fs::write(&path, library.write().unwrap()).unwrap();
    let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    unsafe {
        let handle = dlopen(name.as_ptr(), 2);
        assert!(!handle.is_null());
        let imports = dlsym(handle, c"imports".as_ptr()).cast::<*const c_void>();
        assert_eq!(*imports, dlopen as *const c_void);
    }
}

#[test]
fn programs_for_arm_halt_beside_their_names() {
    const HALT: u16 = 0x52;
    let program = Library::new("program", Door::Halt(HALT))
        .function("main", 3)
        .object("table", vec![Word::Value(0)])
        .function_near("begin", "table")
        .initializer("begin")
        .program("main", "/system/bin/linker64");
    let bytes = program.write().unwrap();
    let image = Image::parse(&bytes, Machine::Arm64).unwrap();
    let entry = image.entry as usize;
    let words = |at: usize| {
        let word = |index: usize| bytes[at + index * 4..][..4].try_into().unwrap();
        [0, 1, 2, 3].map(|index| u32::from_le_bytes(word(index)))
    };
    let text = |at: usize, distance: u32| {
        let rest = &bytes[at.wrapping_add_signed(distance as i32 as isize)..];
        std::ffi::CStr::from_bytes_until_nul(rest).unwrap()
    };
    let [halt, number, name, library] = words(entry);
    assert_eq!(halt, 0xd440_0000 | u32::from(HALT) << 5);
    assert_eq!(number, 3);
    assert_eq!(text(entry, name), c"main");
    assert_eq!(text(entry, library), c"program");
    let begin = entry + 16;
    let [_, distance, name, _] = words(begin);
    assert_eq!(text(begin, name), c"begin");
    let table = image.segments[2].address..image.segments[2].address + image.segments[2].file_len;
    assert!(table.contains(&(begin as u64 + u64::from(distance))));
}
