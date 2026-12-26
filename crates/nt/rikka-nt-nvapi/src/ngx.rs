use std::fs;
use std::path::{Path, PathBuf};

use rikka_nt_kernel::subsystem::{HostFile, RegistryRoot, RegistryValue, ValueData};

use crate::machine::has_cards;

const LIBRARY: &str = "libnvidia-ml.so.1";
const FOLDERS: [&str; 4] = [
    "/run/opengl-driver/lib",
    "/usr/lib",
    "/usr/lib64",
    "/usr/lib/x86_64-linux-gnu",
];
const FOR_WINDOWS: &str = "nvidia/wine";
const RUNTIME: &str = "nvngx.dll";

fn folder() -> Option<PathBuf> {
    FOLDERS.iter().find_map(|folder| {
        let library = fs::canonicalize(Path::new(folder).join(LIBRARY)).ok()?;
        let folder = library.parent()?.join(FOR_WINDOWS);
        folder.join(RUNTIME).is_file().then_some(folder)
    })
}

/// The files of the runtime, for `System32`.
#[must_use]
pub fn ngx_files() -> Vec<HostFile> {
    let folder = has_cards().then(folder).flatten();
    let entries = folder.and_then(|folder| fs::read_dir(folder).ok());
    let libraries = entries.into_iter().flatten().flatten().filter_map(|entry| {
        let file = entry.path();
        let name = file.file_name()?.to_str()?;
        name.ends_with(".dll").then(|| HostFile {
            place: format!("Windows\\System32\\{name}"),
            file: file.clone(),
        })
    });
    libraries.collect()
}

/// Tells programs where the runtime is.
#[must_use]
pub fn ngx_values() -> Vec<RegistryValue> {
    if ngx_files().is_empty() {
        return Vec::new();
    }
    vec![RegistryValue {
        root: RegistryRoot::Machine,
        key: "SOFTWARE\\NVIDIA Corporation\\Global\\NGXCore".to_owned(),
        name: "FullPath",
        data: ValueData::Text("C:\\Windows\\System32".to_owned()),
    }]
}
