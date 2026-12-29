use std::ffi::{CStr, c_void};
use std::mem::transmute;
use std::ptr::null;
use std::sync::Arc;

use libloading::Library;

use crate::{EntryCommands, Instance, Result, vk};

#[cfg(windows)]
const LOADER: &str = "vulkan-1.dll";
#[cfg(unix)]
const LOADER: &str = "libvulkan.so.1";

/// Why there is no Vulkan to talk to.
#[derive(Debug)]
pub struct LoadError(libloading::Error);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot load Vulkan from {LOADER}")
    }
}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// The commands there are before an instance.
#[derive(Clone)]
pub struct Entry {
    find: vk::PFN_vkGetInstanceProcAddr,
    pub(crate) commands: Arc<EntryCommands>,
    library: Arc<Library>,
}

impl Entry {
    /// Opens the loader of the system.
    ///
    /// # Safety
    ///
    /// Running the initializers of the loader must be sound.
    pub unsafe fn load() -> Result<Self, LoadError> {
        let library = unsafe { Library::new(LOADER) }.map_err(LoadError)?;
        let find = unsafe { library.get(b"vkGetInstanceProcAddr\0") }.map_err(LoadError)?;
        let find: vk::PFN_vkGetInstanceProcAddr = *find;
        let commands = EntryCommands::load(|name| find_with(find, vk::Instance::null(), name));
        Ok(Self {
            find,
            commands: Arc::new(commands),
            library: Arc::new(library),
        })
    }

    #[must_use]
    pub fn commands(&self) -> &EntryCommands {
        &self.commands
    }

    /// What finds the commands of instances.
    #[must_use]
    pub const fn find(&self) -> vk::PFN_vkGetInstanceProcAddr {
        self.find
    }

    pub unsafe fn get_instance_proc_addr(
        &self,
        instance: vk::Instance,
        name: &CStr,
    ) -> vk::PFN_vkVoidFunction {
        unsafe { (self.find)(instance, name.as_ptr()) }
    }

    pub unsafe fn create_instance(
        &self,
        create_info: &vk::InstanceCreateInfo<'_>,
    ) -> Result<Instance> {
        let mut handle = vk::Instance::null();
        unsafe { (self.commands.create_instance)(create_info, null(), &raw mut handle) }.ok()?;
        let mut instance = unsafe { Instance::from_raw(handle, self.find) };
        instance.library = Some(self.library.clone());
        Ok(instance)
    }
}

pub(crate) fn find_with(
    find: vk::PFN_vkGetInstanceProcAddr,
    instance: vk::Instance,
    name: &CStr,
) -> *const c_void {
    let found = unsafe { find(instance, name.as_ptr()) };
    unsafe { transmute::<vk::PFN_vkVoidFunction, *const c_void>(found) }
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry").finish_non_exhaustive()
    }
}
