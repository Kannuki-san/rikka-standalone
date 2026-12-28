use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use rikka_nt_image::{LibraryBuilder, LibraryExport, Machine};
use rikka_nt_shared::Mutex;

use crate::cpu::{Answer, DriverFunction, Entry, Frame, driver_stub, number_functions};
use crate::narrow::Width;
use crate::volume::Volume;

/// A function a [`Library`] exports.
#[derive(Clone, Copy, Debug)]
pub struct LibraryFunction {
    /// Its name, unless programs know it only by its number.
    pub name: Option<&'static str>,
    pub ordinal: u16,
    pub function: DriverFunction,
}

/// A library that takes the place of one of Windows.
#[derive(Clone, Debug)]
pub struct Library {
    pub name: &'static str,
    pub exports: Vec<LibraryFunction>,
    /// The functions of other libraries it uses.
    pub imports: Vec<(&'static str, &'static [&'static str])>,
    /// The version programs read in its file.
    pub version: Option<[u16; 4]>,
}

struct Installed {
    library: Library,
    entry: u32,
    imports_at: [Vec<u32>; 2],
}

static INSTALLED: OnceLock<Vec<Installed>> = OnceLock::new();

static BASES: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

unsafe extern "sysv64" fn attached(frame: &mut Frame) -> u64 {
    const ARGUMENTS: usize = 3;
    const PROCESS_ATTACH: u64 = 1;
    if let (Ok(base), Ok(PROCESS_ATTACH)) = (frame.argument(0), frame.argument(1)) {
        BASES.lock().push((frame.number as u32, base));
    }
    frame.drop_arguments(ARGUMENTS);
    1
}

/// The address of a function `library` imports, once the program loaded it.
pub fn library_import(library: &str, function: &str) -> Option<u64> {
    let mut installed = INSTALLED.get()?.iter();
    let Installed {
        library,
        entry,
        imports_at,
    } = installed.find(|known| known.library.name == library)?;
    let mut functions = library.imports.iter().flat_map(|(_, names)| names.iter());
    let place = functions.position(|name| *name == function)?;
    let bases = BASES.lock();
    let (_, base) = bases.iter().find(|(known, _)| known == entry)?;
    let width = Width::of_process();
    let at = imports_at[usize::from(width == Width::Narrow)][place];
    width.read(base + u64::from(at)).ok()
}

pub(crate) fn install(libraries: &[Library], folder: &Path, volume: &mut Volume) -> io::Result<()> {
    const PLACES: [(Machine, &str); 2] = [(Machine::X64, "System32"), (Machine::X86, "SysWOW64")];
    let mut installed = Vec::new();
    let mut files = Vec::new();
    for library in libraries {
        let entry = DriverFunction {
            name: "DllMain",
            answer: Answer::Kernel(Entry(attached)),
            floats: &[],
        };
        let functions = library.exports.iter().map(|export| export.function);
        let functions: Vec<_> = std::iter::once(entry).chain(functions).collect();
        let entry = number_functions(&functions).map_err(io::Error::other)?;
        let mut imports_at = [Vec::new(), Vec::new()];
        for ((machine, place), imports_at) in PLACES.into_iter().zip(&mut imports_at) {
            let code =
                |number, floats: &[usize]| driver_stub(number, floats, machine == Machine::X86);
            let exports = library.exports.iter().zip(entry + 1..);
            let exports = exports.map(|(export, number)| LibraryExport {
                name: export.name,
                ordinal: export.ordinal,
                code: code(number, export.function.floats),
            });
            let mut builder =
                LibraryBuilder::new(machine, library.name, code(entry, &[])).exports(exports);
            if let Some(version) = library.version {
                builder = builder.version(version);
            }
            for (from, names) in &library.imports {
                builder = builder.imports(from, names);
            }
            let file = builder.build();
            files.push((place, library.name, file.bytes));
            *imports_at = file.imports_at;
        }
        installed.push(Installed {
            library: library.clone(),
            entry,
            imports_at,
        });
    }
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    let own = folder.join(format!("{:016x}", hasher.finish()));
    for (place, name, bytes) in files {
        let path = own.join(place).join(name);
        write(&path, &bytes)?;
        volume.provide(&format!("Windows\\{place}\\{name}"), path);
    }
    File::open(&own)?.set_modified(SystemTime::now())?;
    remove_unused(folder);
    let _ = INSTALLED.set(installed);
    Ok(())
}

fn remove_unused(folder: &Path) {
    const KEPT: Duration = Duration::from_hours(30 * 24);
    let is_unused = |entry: &fs::DirEntry| {
        let modified = entry.metadata().and_then(|data| data.modified());
        modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT))
    };
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    for entry in entries.filter(is_unused) {
        if let Err(error) = fs::remove_dir_all(entry.path()) {
            tracing::debug!(%error, "failed to remove old libraries");
        }
    }
}

fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|present| present == contents) {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let fresh = path.with_added_extension(std::process::id().to_string());
    fs::write(&fresh, contents)?;
    fs::rename(fresh, path)
}
