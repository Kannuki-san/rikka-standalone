use rikka_vulkan::{Instance, vk};
use vk::Extension;

/// What every device must offer on top of Vulkan 1.4.
pub(crate) const REQUIRED_EXTENSIONS: [Extension; 2] = [
    Extension::ExtDescriptorHeap,
    Extension::KhrDeviceAddressCommands,
];

/// The features drawing, computing and sharing pictures rest on.
#[derive(Clone, Debug, Default)]
pub struct Features {
    core: vk::PhysicalDeviceFeatures,
    vulkan11: vk::PhysicalDeviceVulkan11Features<'static>,
    vulkan12: vk::PhysicalDeviceVulkan12Features<'static>,
    vulkan13: vk::PhysicalDeviceVulkan13Features<'static>,
    vulkan14: vk::PhysicalDeviceVulkan14Features<'static>,
    heap: vk::PhysicalDeviceDescriptorHeapFeaturesEXT<'static>,
    addresses: vk::PhysicalDeviceDeviceAddressCommandsFeaturesKHR<'static>,
}

impl Features {
    pub(crate) fn required() -> Self {
        Self {
            core: vk::PhysicalDeviceFeatures::default()
                .multi_draw_indirect(true)
                .draw_indirect_first_instance(true)
                .fill_mode_non_solid(true)
                .depth_clamp(true)
                .independent_blend(true)
                .sampler_anisotropy(true)
                .shader_int64(true)
                .shader_int16(true)
                .fragment_stores_and_atomics(true)
                .sample_rate_shading(true)
                .shader_storage_image_write_without_format(true),
            vulkan11: vk::PhysicalDeviceVulkan11Features::default().sampler_ycbcr_conversion(true),
            vulkan12: vk::PhysicalDeviceVulkan12Features::default()
                .timeline_semaphore(true)
                .host_query_reset(true)
                .runtime_descriptor_array(true)
                .shader_sampled_image_array_non_uniform_indexing(true)
                .shader_storage_buffer_array_non_uniform_indexing(true)
                .shader_storage_image_array_non_uniform_indexing(true)
                .buffer_device_address(true)
                .vulkan_memory_model(true)
                .vulkan_memory_model_device_scope(true)
                .draw_indirect_count(true)
                .scalar_block_layout(true)
                .sampler_filter_minmax(true),
            vulkan13: vk::PhysicalDeviceVulkan13Features::default()
                .dynamic_rendering(true)
                .synchronization2(true)
                .maintenance4(true)
                .shader_demote_to_helper_invocation(true),
            vulkan14: vk::PhysicalDeviceVulkan14Features::default().maintenance5(true),
            heap: vk::PhysicalDeviceDescriptorHeapFeaturesEXT::default().descriptor_heap(true),
            addresses: vk::PhysicalDeviceDeviceAddressCommandsFeaturesKHR::default()
                .device_address_commands(true),
        }
    }

    pub(crate) fn offered(instance: &Instance, physical: vk::PhysicalDevice) -> Self {
        let mut offered = Self::default();
        let mut all = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut offered.vulkan11)
            .push_next(&mut offered.vulkan12)
            .push_next(&mut offered.vulkan13)
            .push_next(&mut offered.vulkan14)
            .push_next(&mut offered.heap)
            .push_next(&mut offered.addresses);
        unsafe { instance.get_physical_device_features2(physical, &mut all) };
        let core = all.features;
        Self {
            core,
            vulkan11: unchained(offered.vulkan11, |it| &mut it.p_next),
            vulkan12: unchained(offered.vulkan12, |it| &mut it.p_next),
            vulkan13: unchained(offered.vulkan13, |it| &mut it.p_next),
            vulkan14: unchained(offered.vulkan14, |it| &mut it.p_next),
            heap: unchained(offered.heap, |it| &mut it.p_next),
            addresses: unchained(offered.addresses, |it| &mut it.p_next),
        }
    }

    /// Turns half floats in shaders on where the device has them.
    pub(crate) fn with_half_floats(mut self, offered: &Self) -> Self {
        self.vulkan12.shader_float16 = offered.vulkan12.shader_float16;
        self
    }

    pub(crate) fn missing_from(&self, offered: &Self) -> Vec<&'static str> {
        self.core
            .missing_from(&offered.core)
            .chain(self.vulkan11.missing_from(&offered.vulkan11))
            .chain(self.vulkan12.missing_from(&offered.vulkan12))
            .chain(self.vulkan13.missing_from(&offered.vulkan13))
            .chain(self.vulkan14.missing_from(&offered.vulkan14))
            .chain(self.heap.missing_from(&offered.heap))
            .chain(self.addresses.missing_from(&offered.addresses))
            .collect()
    }

    /// The features as a chain to hand to those who share the device.
    pub fn chained(&mut self) -> vk::PhysicalDeviceFeatures2<'_> {
        vk::PhysicalDeviceFeatures2::default()
            .features(self.core)
            .push_next(&mut self.vulkan11)
            .push_next(&mut self.vulkan12)
            .push_next(&mut self.vulkan13)
            .push_next(&mut self.vulkan14)
            .push_next(&mut self.heap)
            .push_next(&mut self.addresses)
    }

    pub(crate) fn enable<'a>(
        &'a mut self,
        info: vk::DeviceCreateInfo<'a>,
    ) -> vk::DeviceCreateInfo<'a> {
        info.enabled_features(&self.core)
            .push_next(&mut self.vulkan11)
            .push_next(&mut self.vulkan12)
            .push_next(&mut self.vulkan13)
            .push_next(&mut self.vulkan14)
            .push_next(&mut self.heap)
            .push_next(&mut self.addresses)
    }
}

fn unchained<T>(mut structure: T, next: impl Fn(&mut T) -> &mut *mut std::ffi::c_void) -> T {
    *next(&mut structure) = std::ptr::null_mut();
    structure
}

/// Whether compute shaders have the subgroup operations culling uses.
pub(crate) fn counts_ballots(instance: &Instance, physical: vk::PhysicalDevice) -> bool {
    let mut vulkan11 = vk::PhysicalDeviceVulkan11Properties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut vulkan11);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    let operations = vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::BALLOT;
    vulkan11
        .subgroup_supported_stages
        .contains(vk::ShaderStageFlags::COMPUTE)
        && vulkan11.subgroup_supported_operations.contains(operations)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DeviceProperties {
    pub limits: vk::PhysicalDeviceLimits,
    pub vendor_id: u32,
    pub sample_counts: vk::SampleCountFlags,
    pub depth_resolve_modes: vk::ResolveModeFlags,
    pub heap: vk::PhysicalDeviceDescriptorHeapPropertiesEXT<'static>,
}

impl DeviceProperties {
    pub(crate) fn query(instance: &Instance, physical: vk::PhysicalDevice) -> Self {
        let mut vulkan12 = vk::PhysicalDeviceVulkan12Properties::default();
        let mut heap = vk::PhysicalDeviceDescriptorHeapPropertiesEXT::default();
        let mut all = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut vulkan12)
            .push_next(&mut heap);
        unsafe { instance.get_physical_device_properties2(physical, &mut all) };
        let properties = all.properties;
        let limits = properties.limits;
        Self {
            limits,
            vendor_id: properties.vendor_id,
            sample_counts: limits.framebuffer_color_sample_counts
                & limits.framebuffer_depth_sample_counts
                & limits.sampled_image_color_sample_counts,
            depth_resolve_modes: vulkan12.supported_depth_resolve_modes,
            heap: unchained(heap, |it| &mut it.p_next),
        }
    }
}
