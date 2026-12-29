use std::path::{Path, PathBuf};

use crate::kernel::{NVIDIA, NVIDIA_VULKAN, machine};
use crate::manifest::{Manifest, vulkan_manifests};
use crate::shipped::Drivers;

const OTHER_WIDTH: &str = "i686";

#[must_use]
pub fn vulkan_drivers() -> Vec<PathBuf> {
    let kernels = machine().kernels;
    let is_nvidia = kernels.iter().any(|kernel| kernel.name == NVIDIA);
    let shipped = Drivers::shipped().filter(|_| !is_nvidia);
    if let Some(libraries) = shipped.and_then(|drivers| drivers.vulkan_libraries()) {
        return libraries;
    }
    vulkan_manifests()
        .into_iter()
        .filter(|manifest| manifest.named_like(NVIDIA_VULKAN) == is_nvidia)
        .filter(|manifest| !manifest.path.to_string_lossy().contains(OTHER_WIDTH))
        .map(library_of)
        .collect()
}

fn library_of(Manifest { path, library }: Manifest) -> PathBuf {
    let has_folder = library.parent() != Some(Path::new(""));
    let beside = path.ancestors().nth(4);
    let beside = beside.map(|root| root.join("lib").join(&library));
    match beside.filter(|beside| !has_folder && beside.exists()) {
        Some(beside) => beside,
        None => library,
    }
}
