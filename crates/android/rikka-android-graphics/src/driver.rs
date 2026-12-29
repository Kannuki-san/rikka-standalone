use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::sync::OnceLock;

use rikka_gpu_drivers::vulkan_drivers;
use rikka_vulkan::vk;

const LOADER_VERSION: u32 = 5;

type Find = unsafe extern "system" fn(vk::Instance, *const c_char) -> vk::PFN_vkVoidFunction;
type Negotiate = unsafe extern "system" fn(*mut u32) -> vk::Result;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Driver {
    find: Find,
}

impl Driver {
    pub(crate) fn get() -> Option<Self> {
        static DRIVER: OnceLock<Option<Driver>> = OnceLock::new();
        *DRIVER.get_or_init(|| {
            let driver = vulkan_drivers().iter().find_map(|path| Self::open(path));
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

    pub(crate) fn command(self, instance: vk::Instance, name: &CStr) -> Option<*const ()> {
        let found = unsafe { (self.find)(instance, name.as_ptr()) };
        found.map(|command| command as *const ())
    }
}
