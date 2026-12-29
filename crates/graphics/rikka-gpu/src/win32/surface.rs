use std::sync::Arc;

use rikka_vulkan::vk;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::core::device::RenderDevice;
use crate::error::{Error, Result};
use crate::win32::Presentation;

pub(crate) const READABLE_USAGE: vk::ImageUsageFlags =
    vk::ImageUsageFlags::SAMPLED.union(vk::ImageUsageFlags::TRANSFER_SRC);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceFit {
    pub extent: vk::Extent2D,
    pub readable: bool,
}

pub struct Surface {
    device: Arc<RenderDevice>,
    handle: vk::SurfaceKHR,
}

impl Surface {
    pub fn new(device: Arc<RenderDevice>, window: isize) -> Result<Surface> {
        presenting(&device)?;
        let instance = device.instance().handle().clone();
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|error| Error::Unsupported(format!("no module handle: {error}")))?;
        let info = vk::Win32SurfaceCreateInfoKHR::default()
            .hinstance(module.0 as isize)
            .hwnd(window);
        let handle = unsafe { instance.create_win32_surface(&info)? };
        let surface = Surface {
            device: device.clone(),
            handle,
        };
        let supported = unsafe {
            instance.get_physical_device_surface_support(
                device.physical(),
                device.queue_family(),
                handle,
            )?
        };
        if !supported {
            return Err(Error::Unsupported(
                "the graphics queue cannot present to this window".into(),
            ));
        }
        Ok(surface)
    }

    pub fn fit(&self, requested: vk::Extent2D) -> Result<Option<SurfaceFit>> {
        let capabilities = self.capabilities()?;
        let extent = match capabilities.current_extent.width {
            u32::MAX => vk::Extent2D {
                width: requested.width.clamp(
                    capabilities.min_image_extent.width,
                    capabilities.max_image_extent.width,
                ),
                height: requested.height.clamp(
                    capabilities.min_image_extent.height,
                    capabilities.max_image_extent.height,
                ),
            },
            _ => capabilities.current_extent,
        };
        Ok((extent.width > 0 && extent.height > 0).then(|| SurfaceFit {
            extent,
            readable: capabilities.supported_usage_flags.contains(READABLE_USAGE),
        }))
    }

    pub fn device(&self) -> &Arc<RenderDevice> {
        &self.device
    }

    pub(crate) fn handle(&self) -> vk::SurfaceKHR {
        self.handle
    }

    pub(crate) fn capabilities(&self) -> Result<vk::SurfaceCapabilitiesKHR> {
        let asked = vk::PhysicalDeviceSurfaceInfo2KHR::default().surface(self.handle);
        let mut told = vk::SurfaceCapabilities2KHR::default();
        let instance = self.device.instance().handle();
        unsafe {
            instance.get_physical_device_surface_capabilities2(
                self.device.physical(),
                &asked,
                &mut told,
            )?;
        }
        Ok(told.surface_capabilities)
    }

    pub(crate) fn formats(&self) -> Result<Vec<vk::SurfaceFormatKHR>> {
        let asked = vk::PhysicalDeviceSurfaceInfo2KHR::default().surface(self.handle);
        let instance = self.device.instance().handle();
        let told = unsafe {
            instance.get_physical_device_surface_formats2(self.device.physical(), &asked)?
        };
        Ok(told.iter().map(|told| told.surface_format).collect())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { self.device.instance().handle().destroy_surface(self.handle) };
    }
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface").finish_non_exhaustive()
    }
}

pub(crate) fn presenting(device: &RenderDevice) -> Result<Presentation> {
    device
        .presentation()
        .ok_or_else(|| Error::Unsupported("device cannot present to windows".into()))
}
