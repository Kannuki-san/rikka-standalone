use std::ffi::CStr;
use std::ptr::null;
use std::sync::Arc;

use libloading::Library;

use crate::entry::find_with;
use crate::{Device, InstanceCommands, Replaced, Result, vk};

/// An instance with the commands for it and its physical devices.
///
/// Clones stand for the same instance; nothing is destroyed by dropping one.
#[derive(Clone)]
pub struct Instance {
    pub(crate) handle: vk::Instance,
    pub(crate) commands: Arc<InstanceCommands>,
    pub(crate) library: Option<Arc<Library>>,
}

impl Instance {
    /// The instance of a handle, with commands `find` knows.
    ///
    /// # Safety
    ///
    /// The instance must exist, `find` must know its commands, and the loader
    /// must stay open for as long as a clone is used.
    #[must_use]
    pub unsafe fn from_raw(handle: vk::Instance, find: vk::PFN_vkGetInstanceProcAddr) -> Self {
        let commands = InstanceCommands::load(|name| find_with(find, handle, name));
        Self {
            handle,
            commands: Arc::new(commands),
            library: None,
        }
    }

    #[must_use]
    pub const fn handle(&self) -> vk::Instance {
        self.handle
    }

    #[must_use]
    pub fn commands(&self) -> &InstanceCommands {
        &self.commands
    }

    pub unsafe fn create_device(
        &self,
        physical_device: vk::PhysicalDevice,
        create_info: &vk::DeviceCreateInfo<'_>,
    ) -> Result<Device> {
        let mut handle = vk::Device::null();
        unsafe {
            (self.commands.create_device)(physical_device, create_info, null(), &raw mut handle)
        }
        .ok()?;
        Ok(unsafe { self.device(handle) })
    }

    /// A device of this instance that already exists.
    ///
    /// # Safety
    ///
    /// The device must have been made by this instance and still exist.
    #[must_use]
    pub unsafe fn device(&self, handle: vk::Device) -> Device {
        let find = self.commands.get_device_proc_addr;
        let mut device = unsafe { Device::from_raw(handle, find) };
        device.library = self.library.clone();
        device
    }

    /// The commands of a device that newer ones have replaced.
    ///
    /// # Safety
    ///
    /// The device must have been made by this instance and still exist.
    #[must_use]
    pub unsafe fn replaced(&self, device: vk::Device) -> Replaced {
        unsafe { Replaced::from_raw(device, self.commands.get_device_proc_addr) }
    }

    pub unsafe fn get_device_proc_addr(
        &self,
        device: vk::Device,
        name: &CStr,
    ) -> vk::PFN_vkVoidFunction {
        unsafe { (self.commands.get_device_proc_addr)(device, name.as_ptr()) }
    }

    /// What a physical device is and what its limits are.
    pub unsafe fn device_properties(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> vk::PhysicalDeviceProperties {
        let mut told = vk::PhysicalDeviceProperties2::default();
        unsafe { self.get_physical_device_properties2(physical_device, &mut told) };
        told.properties
    }

    /// The features a physical device had from the start of Vulkan.
    pub unsafe fn device_features(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> vk::PhysicalDeviceFeatures {
        let mut told = vk::PhysicalDeviceFeatures2::default();
        unsafe { self.get_physical_device_features2(physical_device, &mut told) };
        told.features
    }

    /// The heaps and types of memory of a physical device.
    pub unsafe fn device_memory(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> vk::PhysicalDeviceMemoryProperties {
        let mut told = vk::PhysicalDeviceMemoryProperties2::default();
        unsafe { self.get_physical_device_memory_properties2(physical_device, &mut told) };
        told.memory_properties
    }

    /// What images and buffers of a format can be used for.
    pub unsafe fn device_format(
        &self,
        physical_device: vk::PhysicalDevice,
        format: vk::Format,
    ) -> vk::FormatProperties3<'static> {
        let mut wide = vk::FormatProperties3::default();
        let mut told = vk::FormatProperties2::default().push_next(&mut wide);
        unsafe {
            self.get_physical_device_format_properties2(physical_device, format, &mut told);
        }
        wide.p_next = std::ptr::null_mut();
        wide
    }

    /// The families of queues of a physical device.
    pub unsafe fn device_queue_families(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> Vec<vk::QueueFamilyProperties> {
        let told = unsafe { self.get_physical_device_queue_family_properties2(physical_device) };
        told.into_iter()
            .map(|family| family.queue_family_properties)
            .collect()
    }

    /// The extensions a physical device offers.
    pub unsafe fn device_extensions(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> Result<vk::ExtensionSet> {
        let offered = unsafe { self.enumerate_device_extension_properties(physical_device, None) }?;
        Ok(offered.as_slice().into())
    }
}

impl std::fmt::Debug for Instance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Instance").field(&self.handle).finish()
    }
}
