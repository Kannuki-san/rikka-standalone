use rikka_vulkan::{Instance, vk};
use vk::Extension;

pub(crate) const SURFACE_EXTENSIONS: [Extension; 3] = [
    Extension::KhrGetSurfaceCapabilities2,
    Extension::KhrSurface,
    Extension::KhrWin32Surface,
];

/// How a device shows its images in windows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Presentation {
    pub(crate) is_incremental: bool,
}

impl Presentation {
    pub(crate) fn probe(
        instance: &Instance,
        physical: vk::PhysicalDevice,
        family: u32,
        offered: &vk::ExtensionSet,
    ) -> Option<Self> {
        if !offered.contains(Extension::KhrSwapchain) {
            return None;
        }
        let presents =
            unsafe { instance.get_physical_device_win32_presentation_support(physical, family) };
        presents.then(|| Self {
            is_incremental: offered.contains(Extension::KhrIncrementalPresent),
        })
    }

    pub(crate) fn extensions(self) -> impl Iterator<Item = Extension> {
        let incremental = self
            .is_incremental
            .then_some(Extension::KhrIncrementalPresent);
        [Extension::KhrSwapchain].into_iter().chain(incremental)
    }
}

pub(crate) fn adapter_luid(instance: &Instance, physical: vk::PhysicalDevice) -> Option<[u8; 8]> {
    let mut vulkan11 = vk::PhysicalDeviceVulkan11Properties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut vulkan11);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    vulkan11
        .device_luid_valid
        .get()
        .then_some(vulkan11.device_luid)
}
