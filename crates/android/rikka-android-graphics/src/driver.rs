use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ash::vk;
use rikka_gpu_drivers::Drivers;

const MANIFESTS: [&str; 3] = [
    "/run/opengl-driver/share/vulkan/icd.d",
    "/etc/vulkan/icd.d",
    "/usr/share/vulkan/icd.d",
];
const NVIDIA: &str = "nvidia";
const NODES: &str = "/dev/dri";
const LOADER_VERSION: u32 = 5;

type Find = unsafe extern "system" fn(vk::Instance, *const c_char) -> vk::PFN_vkVoidFunction;
type Negotiate = unsafe extern "system" fn(*mut u32) -> vk::Result;

/// The driver of the host's graphics processor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Driver {
    find: Find,
}

impl Driver {
    /// The driver, which is opened once.
    pub(crate) fn get() -> Option<Self> {
        static DRIVER: OnceLock<Option<Driver>> = OnceLock::new();
        *DRIVER.get_or_init(|| {
            let driver = candidates().iter().find_map(|path| Self::open(path));
            if driver.is_none() {
                tracing::error!("no vulkan driver of the host is usable");
            }
            driver
        })
    }

    fn open(path: &Path) -> Option<Self> {
        let name = CString::new(path.to_str()?).ok()?;
        let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if library.is_null() {
            let reason = unsafe { libc::dlerror() };
            let reason = (!reason.is_null()).then(|| unsafe { CStr::from_ptr(reason) });
            tracing::warn!(path = %path.display(), ?reason, "failed to open vulkan driver");
            return None;
        }
        let symbol = |name: &CStr| {
            let found = unsafe { libc::dlsym(library, name.as_ptr()) };
            (!found.is_null()).then_some(found)
        };
        if let Some(negotiate) = symbol(c"vk_icdNegotiateLoaderICDInterfaceVersion") {
            let negotiate: Negotiate = unsafe { std::mem::transmute(negotiate) };
            let mut version = LOADER_VERSION;
            if unsafe { negotiate(&mut version) } != vk::Result::SUCCESS {
                return None;
            }
        }
        let find = symbol(c"vk_icdGetInstanceProcAddr")?;
        let find = unsafe { std::mem::transmute::<*mut c_void, Find>(find) };
        Some(Self { find })
    }

    /// The driver's own command of a name.
    pub(crate) fn command(self, instance: vk::Instance, name: &CStr) -> Option<*const ()> {
        let found = unsafe { (self.find)(instance, name.as_ptr()) };
        found.map(|command| command as *const ())
    }
}

fn is_nvidia() -> bool {
    let nodes = fs::read_dir(NODES).into_iter().flatten().flatten();
    nodes
        .filter_map(|node| node.file_name().into_string().ok())
        .filter(|name| name.starts_with("renderD"))
        .any(|name| {
            let driver = fs::read_link(format!("/sys/class/drm/{name}/device/driver"));
            driver.is_ok_and(|driver| driver.file_name().is_some_and(|name| name == NVIDIA))
        })
}

/// The libraries of drivers that fit this machine, best first.
fn candidates() -> Vec<PathBuf> {
    if !is_nvidia()
        && let Some(libraries) = Drivers::shipped().and_then(|drivers| drivers.vulkan_libraries())
    {
        return libraries;
    }
    let manifests = MANIFESTS
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok());
    let mut manifests: Vec<_> = manifests
        .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.contains(NVIDIA) == is_nvidia() && !name.contains("i686")
        })
        .collect();
    manifests.sort();
    manifests
        .iter()
        .filter_map(|manifest| library_of(manifest))
        .collect()
}

fn library_of(manifest: &Path) -> Option<PathBuf> {
    let text = fs::read(manifest).ok()?;
    let manifest_value: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let library = Path::new(manifest_value.get("ICD")?.get("library_path")?.as_str()?);
    let has_folder = library.components().count() > 1;
    match has_folder {
        true => Some(manifest.parent()?.join(library)),
        false => {
            let beside = manifest.ancestors().nth(4)?.join("lib").join(library);
            Some(if beside.exists() {
                beside
            } else {
                library.to_owned()
            })
        }
    }
}
