//! What a maker of devices adds to Android so that apps reach the graphics
//! processor: here the driver of the host itself, called inside the process of
//! the app.

mod commands;
mod device;
mod driver;
mod handle;
mod images;
mod instance;
mod mapper;
mod notes;
mod signals;

use rikka_android_cpu::{GATE, HostFunction, Launch};
use rikka_android_elf::{Error, Library, Word};

/// The name of our libraries among those of other makers.
pub use rikka_android_gralloc::HARDWARE;

const MODULE_TAG: u64 = 0x4857_4d54;
const MODULE_VERSION: u64 = 1;
const HARDWARE_VERSION: u64 = 0x100;
const MODULE_WORDS: usize = 16;
const VULKAN: &str = "vulkan";

/// The files of the libraries, by their names.
pub fn libraries() -> Result<[(String, Vec<u8>); 2], Error> {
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
    let vulkan = Library::new(name.clone(), GATE)
        .function("open", number())
        .object("methods", vec![Word::Address("open".to_owned())])
        .object("HMI", module)
        .write()?;
    let mapper = format!("mapper.{HARDWARE}.so");
    let library = Library::new(mapper.clone(), GATE)
        .function("AIMapper_loadIMapper", number())
        .write()?;
    Ok([(name, vulkan), (mapper, library)])
}

/// The number of the first of our functions in every program.
const FIRST_FUNCTION: u32 = 1;

/// Lets a program call what the libraries need. It has to be the first to do so
/// with the launch.
pub fn serve(launch: &mut Launch) {
    let functions = [
        HostFunction::new(instance::open as *const (), 0),
        HostFunction::new(mapper::load as *const (), 0),
    ];
    for (function, expected) in functions.into_iter().zip(FIRST_FUNCTION..) {
        let number = launch.serve(function);
        debug_assert_eq!(number, expected);
    }
}
