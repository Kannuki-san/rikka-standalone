use std::fs;
use std::io;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;

use rikka_android_elf::{Image, Machine, Symbols};

use crate::gate::{HostFunction, call_guest, guest_pointer};
use crate::mapping::Mapped;
use crate::patches::{overwrite, redirect_set_action};
use crate::thread::{Keys, end, release, release_with};

const C_LIBRARY: &str = "/bionic/libc.so";
const RETURN: u8 = 0xc3;

/// Functions that do nothing, by their libraries.
pub(crate) static LEFT_OUT: OnceLock<Vec<(&str, &str)>> = OnceLock::new();

/// Where the program finds the address of our own way to set one.
pub(crate) static SET_ACTION_DOOR: AtomicU64 = AtomicU64::new(0);

/// Makes the C library fit to share its process, once the dynamic linker has
/// loaded it and before the program itself begins.
pub(crate) extern "C" fn prepare() {
    if let Err(error) = share_c_library() {
        eprintln!("failed to prepare the c library of android: {error}");
        std::process::abort();
    }
    for (library, function) in LEFT_OUT.get().into_iter().flatten() {
        let place = guest_symbol(library, function);
        if let Some(Err(error)) = place.map(|place| overwrite(place, &[RETURN])) {
            eprintln!("failed to leave {function} out: {error}");
        }
    }
}

fn share_c_library() -> io::Result<()> {
    let missing = |what| io::Error::new(io::ErrorKind::NotFound, what);
    let (path, base) = find_mapped(C_LIBRARY)?.ok_or_else(|| missing("no c library is loaded"))?;
    let image = Image::parse(&fs::read(path)?, Machine::X86_64).map_err(io::Error::other)?;
    let library = Mapped { image, base };
    redirect_set_action(&library)?;
    let symbols = unsafe { Symbols::in_memory(&library.image, base) }
        .ok_or_else(|| missing("c library has no symbols"))?;
    let find = |name| symbols.find(name).ok_or_else(|| missing(name));
    let create = find("pthread_key_create")?;
    let set_specific = find("pthread_setspecific")?;
    let create = |destructor: u64| {
        let mut key = 0_u32;
        let arguments = [&raw mut key as u64, destructor, 0, 0, 0, 0];
        match unsafe { call_guest(create, arguments) } as i32 {
            0 => Ok(key),
            code => Err(io::Error::from_raw_os_error(code)),
        }
    };
    let ending = guest_pointer(HostFunction::new(end as *const (), 0))
        .ok_or_else(|| missing("no room for functions"))?;
    release_with(Keys {
        ending: create(ending)?,
        release: create(release as *const () as u64)?,
        set_specific,
    });
    Ok(())
}

/// The address of what a library of the program exports. The program has to have
/// loaded the library.
pub fn guest_symbol(library: &str, name: &str) -> Option<u64> {
    let (path, base) = find_mapped(library).ok()??;
    let image = Image::parse(&fs::read(path).ok()?, Machine::X86_64).ok()?;
    unsafe { Symbols::in_memory(&image, base) }?.find(name)
}

fn find_mapped(ending: &str) -> io::Result<Option<(String, u64)>> {
    let maps = fs::read_to_string("/proc/self/maps")?;
    let found = maps.lines().find_map(|line| {
        let path = &line[line.find('/')?..];
        let base = u64::from_str_radix(line.split('-').next()?, 16).ok()?;
        path.ends_with(ending).then(|| (path.to_owned(), base))
    });
    Ok(found)
}
