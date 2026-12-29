use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rikka_landlock::{Access, Landlock};

/// The argument that keeps a workshop inside the folder it is started in.
pub(crate) const CONFINED: &str = "--confined";

/// What the system itself is read from. Everything else may hold files of the person or of other
/// programs.
const SYSTEM: [&str; 14] = [
    "/bin",
    "/etc",
    "/lib",
    "/lib64",
    "/nix",
    "/proc",
    "/usr",
    "/run/opengl-driver",
    "/run/opengl-driver-32",
    "/run/current-system",
    "/run/udev",
    "/sys/class",
    "/sys/devices",
    "/var/cache/fontconfig",
];

/// What makes drawing quick, kept from one start to the next.
const CACHES: [&str; 6] = [
    "fontconfig",
    "mesa_shader_cache",
    "nvidia",
    "rikka/fonts",
    "rikka/renderer",
    "rikka/video-editor",
];

/// Closes every file but the system's, those in the working folder and the caches. It has to run
/// before the first thread starts.
pub(crate) fn enter() -> io::Result<()> {
    let mut limits = Landlock::new().allow(std::env::current_dir()?, Access::Change);
    for place in SYSTEM {
        limits = limits.allow(place, Access::Read);
    }
    limits = limits.allow("/dev", Access::Change);
    for place in program_folders() {
        limits = limits.allow(place, Access::Read);
    }
    if let Some(caches) = rikka_dirs::cache_home() {
        for cache in CACHES {
            let cache = caches.join(cache);
            fs::create_dir_all(&cache)?;
            limits = limits.allow(cache, Access::Change);
        }
    }
    match limits.apply()? {
        true => Ok(()),
        false => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this kernel has no Landlock, without which a chat could reach every file",
        )),
    }
}

/// Where the program and what ships with it lie, which is under the home folder in development.
fn program_folders() -> Vec<PathBuf> {
    let Ok(program) = std::env::current_exe() else {
        return Vec::new();
    };
    let real = program.canonicalize().ok();
    [Some(program), real]
        .into_iter()
        .flatten()
        .filter_map(|program| program.parent().map(Path::to_path_buf))
        .collect()
}
