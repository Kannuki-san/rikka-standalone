use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, PoisonError};

use rikka_android_cpu::{
    GATE, HostFunction, Launch, answer_foreign_calls, closure_pointer, look_at_faults,
};
use rikka_android_elf::{Door, Library, Word};

use crate::calls::answer_unknown;
use crate::loader::{program, start};
use crate::thread::call;
use crate::{Error, Result, jni, pages, signals};

/// The name by which Android's runtime is told of the bridge.
pub const LIBRARY: &str = "librikka_bridge.so";
const VERSION: u64 = 8;
const PROCESSOR: &CStr = c"arm64-v8a";
const FIRST_FUNCTION: u32 = 5;
const CALL_CHECK_LIBRARY: &str = "/bionic/libdl.so";
const CALL_CHECKS: [&str; 2] = ["__cfi_slowpath", "__cfi_slowpath_diag"];

type Function = (&'static str, *const ());

const FUNCTIONS: [Function; 20] = [
    ("initialize", initialize as *const ()),
    ("load_library", load_library as *const ()),
    ("get_trampoline", get_trampoline as *const ()),
    ("is_supported", is_supported as *const ()),
    ("get_app_env", get_environment as *const ()),
    ("is_compatible_with", is_compatible_with as *const ()),
    ("get_signal_handler", nothing as *const ()),
    ("unload_library", unload_library as *const ()),
    ("get_error", get_error as *const ()),
    ("is_path_supported", is_path_supported as *const ()),
    ("unused", nothing as *const ()),
    ("create_namespace", create_namespace as *const ()),
    ("link_namespaces", link_namespaces as *const ()),
    ("load_library_in", load_library_in as *const ()),
    ("get_vendor_namespace", nothing as *const ()),
    (
        "get_exported_namespace",
        get_exported_namespace as *const (),
    ),
    ("before_fork", nothing as *const ()),
    (
        "get_trampoline_for_call",
        get_trampoline_for_call as *const (),
    ),
    (
        "get_trampoline_for_pointer",
        get_trampoline_for_pointer as *const (),
    ),
    ("is_foreign", is_foreign as *const ()),
];

/// The library Android's runtime loads for the bridge.
pub fn library() -> Result<Vec<u8>> {
    let mut library = Library::new(LIBRARY, Door::Gate(GATE));
    let mut words = vec![Word::Value(VERSION)];
    for ((name, _), number) in FUNCTIONS.into_iter().zip(FIRST_FUNCTION..) {
        library = library.function(name, number);
        words.push(Word::Address(name.to_owned()));
    }
    let library = library.object("NativeBridgeItf", words).write();
    library.map_err(|error| Error::Image(LIBRARY.to_owned(), error))
}

/// Lets a program call what the library needs. The launch has to serve the
/// functions for graphics already, and nothing else.
pub fn serve(launch: &mut Launch) {
    for ((_, function), expected) in FUNCTIONS.into_iter().zip(FIRST_FUNCTION..) {
        let number = launch.serve(HostFunction::new(function, 0));
        debug_assert_eq!(number, expected);
    }
}

/// Lets libraries of the machine call functions for ARM64. Those built with
/// checks of where calls go know no such functions, and would end the program.
#[must_use]
pub fn without_call_checks(launch: Launch) -> Launch {
    CALL_CHECKS.into_iter().fold(launch, |launch, check| {
        launch.without(CALL_CHECK_LIBRARY, check)
    })
}

#[repr(C)]
struct Environment {
    architecture: *const c_char,
    processor: *const c_char,
    second_processor: *const c_char,
    processors: *const [*const c_char; 1],
    processor_count: i32,
}

unsafe impl Sync for Environment {}

struct Names([*const c_char; 1]);

unsafe impl Sync for Names {}

extern "C" fn get_environment() -> *const Environment {
    static PROCESSORS: Names = Names([PROCESSOR.as_ptr()]);
    static ENVIRONMENT: Environment = Environment {
        architecture: c"aarch64".as_ptr(),
        processor: PROCESSOR.as_ptr(),
        second_processor: c"".as_ptr(),
        processors: &raw const PROCESSORS.0,
        processor_count: 1,
    };
    &raw const ENVIRONMENT
}

#[repr(C)]
struct RuntimeFunctions {
    get_shorty: u64,
}

static GET_SHORTY: AtomicU64 = AtomicU64::new(0);

extern "C" fn nothing() -> u64 {
    0
}

extern "C" fn is_compatible_with(_: u32) -> bool {
    true
}

unsafe extern "C" fn initialize(functions: *const RuntimeFunctions) -> bool {
    GET_SHORTY.store(unsafe { (*functions).get_shorty }, Ordering::Release);
    look_at_faults(signals::look_at_fault);
    match start() {
        Ok(()) => {
            answer_foreign_calls(pages::contain, Box::new(answer_unknown));
            true
        }
        Err(error) => {
            tracing::error!(%error, "libraries for ARM64 cannot be used");
            false
        }
    }
}

unsafe extern "C" fn is_path_supported(folders: *const c_char) -> bool {
    const ENDINGS: [&str; 2] = ["/arm64", "/arm64-v8a"];
    let folders = unsafe { CStr::from_ptr(folders) }.to_string_lossy();
    let mut folders = folders.split(':');
    folders.any(|folder| ENDINGS.iter().any(|ending| folder.ends_with(ending)))
}

unsafe extern "C" fn is_supported(path: *const c_char) -> bool {
    const MACHINE_AT: usize = 18;
    const ARM64: u8 = 183;
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    let bytes = std::fs::File::open(&*path).and_then(|file| {
        let mut start = [0; MACHINE_AT + 1];
        std::io::Read::read_exact(&mut { file }, &mut start)?;
        Ok(start)
    });
    match bytes {
        Ok(start) => start[MACHINE_AT] == ARM64,
        Err(_) => path.contains("/arm64"),
    }
}

fn ask<const LEN: usize>(function: u64, arguments: [u64; LEN]) -> u64 {
    let prepare = |cpu: &mut rikka_arm64::Cpu| cpu.x[..LEN].copy_from_slice(&arguments);
    call(function, prepare, |cpu| cpu.x[0])
}

unsafe extern "C" fn load_library(path: *const c_char, flags: i32) -> u64 {
    ask(program().open, [path as u64, flags as u64])
}

unsafe extern "C" fn load_library_in(path: *const c_char, flags: i32, namespace: u64) -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct Extension {
        flags: u64,
        reserved: [u64; 2],
        files: [i32; 2],
        offset: u64,
        namespace: u64,
    }
    const USES_NAMESPACE: u64 = 0x200;
    if namespace == 0 {
        return unsafe { load_library(path, flags) };
    }
    let extension = Extension {
        flags: USES_NAMESPACE,
        namespace,
        ..Extension::default()
    };
    let extension = &raw const extension as u64;
    ask(program().open_in, [path as u64, flags as u64, extension])
}

extern "C" fn unload_library(library: u64) -> i32 {
    ask(program().close, [library]) as i32
}

extern "C" fn get_error() -> u64 {
    ask(program().error, [])
}

extern "C" fn create_namespace(
    name: u64,
    first_folders: u64,
    folders: u64,
    kind: u64,
    permitted: u64,
    parent: u64,
) -> u64 {
    static TELLING: Once = Once::new();
    TELLING.call_once(|| {
        if jni::tell_processor(PROCESSOR).is_none() {
            tracing::warn!("the app is not told that it runs on ARM64");
        }
    });
    let arguments = [name, first_folders, folders, kind, permitted, parent];
    ask(program().create_namespace, arguments)
}

extern "C" fn link_namespaces(from: u64, to: u64, libraries: u64) -> bool {
    ask(program().link_namespaces, [from, to, libraries]) & 0xff != 0
}

extern "C" fn get_exported_namespace(name: u64) -> u64 {
    ask(program().exported_namespace, [name])
}

unsafe extern "C" fn get_trampoline(
    library: u64,
    name: *const c_char,
    shorty: *const c_char,
    len: u32,
) -> u64 {
    unsafe { get_trampoline_for_call(library, name, shorty, len, 0) }
}

unsafe extern "C" fn get_trampoline_for_call(
    library: u64,
    name: *const c_char,
    shorty: *const c_char,
    len: u32,
    kind: i32,
) -> u64 {
    match ask(program().find, [library, name as u64]) {
        0 => 0,
        function => unsafe { get_trampoline_for_pointer(function, shorty, len, kind) },
    }
}

unsafe extern "C" fn get_trampoline_for_pointer(
    function: u64,
    shorty: *const c_char,
    _: u32,
    kind: i32,
) -> u64 {
    const CRITICAL: i32 = 2;
    type Known = HashMap<(u64, Option<CString>, bool), u64>;
    static TRAMPOLINES: Mutex<Option<Known>> = Mutex::new(None);
    learn_runtime();
    let is_critical = kind == CRITICAL;
    let shorty = (!shorty.is_null()).then(|| unsafe { CStr::from_ptr(shorty) }.to_owned());
    let mut trampolines = TRAMPOLINES.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (function, shorty, is_critical);
    let trampolines = trampolines.get_or_insert_default();
    if let Some(known) = trampolines.get(&key) {
        return *known;
    }
    let closure = jni::answer(function, key.1.as_deref(), is_critical);
    let trampoline = closure_pointer(closure).unwrap_or(0);
    trampolines.insert(key, trampoline);
    trampoline
}

fn learn_runtime() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if jni::learn(GET_SHORTY.load(Ordering::Acquire)).is_none() {
            tracing::error!("the runtime does not tell its functions");
        }
    });
}

extern "C" fn is_foreign(function: u64) -> bool {
    pages::contain(function)
}
