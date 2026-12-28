//! What a maker of devices adds to Android so that apps reach the graphics
//! processor: here the driver of the host itself, called inside the process of
//! the app.

mod caches;
mod commands;
mod device;
mod driver;
mod handle;
mod heap;
mod images;
mod instance;
mod mapper;
mod notes;
mod signals;

use rikka_android_cpu::{GATE, HostFunction, Launch};
use rikka_android_elf::{Door, Error, Library, Word};

/// The name of our libraries among those of other makers.
pub use rikka_android_gralloc::HARDWARE;

const MODULE_TAG: u64 = 0x4857_4d54;
const MODULE_VERSION: u64 = 1;
const HARDWARE_VERSION: u64 = 0x100;
const MODULE_WORDS: usize = 16;
const VULKAN: &str = "vulkan";
const HEAP: &str = "libdmabufheap.so";
/// The functions of that library, all of which take the length third.
const HEAP_ALLOCATE: [&str; 8] = [
    "_ZN15BufferAllocator5AllocERKNSt3__112basic_stringIcNS0_11char_traitsIcEENS0_9allocatorIcEEEEmj",
    "_ZN15BufferAllocator5AllocERKNSt3__112basic_stringIcNS0_11char_traitsIcEENS0_9allocatorIcEEEEmjm",
    "_ZN15BufferAllocator11AllocSystemEbmj",
    "_ZN15BufferAllocator11AllocSystemEbmjm",
    "DmabufHeapAlloc",
    "DmabufHeapAlloc2",
    "DmabufHeapAllocSystem",
    "DmabufHeapAllocSystem2",
];
const HEAP_NOTHING: [&str; 6] = [
    "_ZN15BufferAllocatorC1Ev",
    "_ZN15BufferAllocatorC2Ev",
    "_ZN15BufferAllocatorD1Ev",
    "_ZN15BufferAllocatorD2Ev",
    "_ZN15BufferAllocator12CpuSyncStartEj8SyncType",
    "_ZN15BufferAllocator10CpuSyncEndEj8SyncType",
];

/// A library of ours for programs of Android.
#[derive(Clone, Debug)]
pub struct Shared {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Whether it takes the place of one of Android's own.
    pub is_replacement: bool,
}

/// The libraries programs find.
pub fn libraries() -> Result<[Shared; 3], Error> {
    let mut numbers = FIRST_FUNCTION..;
    let mut number = || numbers.next().unwrap_or_default();
    let name = format!("{VULKAN}.{HARDWARE}.so");
    let mut module = vec![
        Word::Value(MODULE_TAG | MODULE_VERSION << 32 | HARDWARE_VERSION << 48),
        Word::Text(VULKAN.to_owned()),
        Word::Text("Rikka".to_owned()),
        Word::Text("Rikka".to_owned()),
        Word::Address("methods".to_owned()),
    ];
    module.resize(MODULE_WORDS * 2, Word::Value(0));
    let vulkan = Library::new(name.clone(), Door::Gate(GATE))
        .function("open", number())
        .object("methods", vec![Word::Address("open".to_owned())])
        .object("HMI", module)
        .write()?;
    let mapper = format!("mapper.{HARDWARE}.so");
    let library = Library::new(mapper.clone(), Door::Gate(GATE))
        .function("AIMapper_loadIMapper", number())
        .write()?;
    let (allocate, nothing) = (number(), number());
    let heap = HEAP_ALLOCATE
        .into_iter()
        .fold(Library::new(HEAP, Door::Gate(GATE)), |library, name| {
            library.function(name, allocate)
        });
    let heap = HEAP_NOTHING
        .into_iter()
        .fold(heap, |library, name| library.function(name, nothing));
    let shared = |name: String, bytes, is_replacement| Shared {
        name,
        bytes,
        is_replacement,
    };
    Ok([
        shared(name, vulkan, false),
        shared(mapper, library, false),
        shared(HEAP.to_owned(), heap.write()?, true),
    ])
}

/// The number of the first of our functions in every program.
const FIRST_FUNCTION: u32 = 1;

/// Lets a program call what the libraries need. It has to be the first to do so
/// with the launch.
pub fn serve(launch: &mut Launch) {
    let functions = [
        HostFunction::new(instance::open as *const (), 0),
        HostFunction::new(mapper::load as *const (), 0),
        HostFunction::new(heap::allocate as *const (), 0),
        HostFunction::new(heap::nothing as *const (), 0),
    ];
    for (function, expected) in functions.into_iter().zip(FIRST_FUNCTION..) {
        let number = launch.serve(function);
        debug_assert_eq!(number, expected);
    }
}
