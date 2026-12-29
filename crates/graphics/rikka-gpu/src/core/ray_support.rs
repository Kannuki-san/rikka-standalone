use rikka_vulkan::{Instance, vk};
use vk::Extension;

pub(crate) const EXTENSIONS: [Extension; 3] = [
    Extension::KhrAccelerationStructure,
    Extension::KhrRayQuery,
    Extension::KhrDeferredHostOperations,
];

/// What tracing rays asks of its buffers.
#[derive(Clone, Copy, Debug)]
pub struct RayTracing {
    pub scratch_alignment: u64,
}

impl RayTracing {
    pub(crate) fn new(instance: &Instance, physical: vk::PhysicalDevice) -> Self {
        let mut structures = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut structures);
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        let alignment = structures.min_acceleration_structure_scratch_offset_alignment;
        Self {
            scratch_alignment: u64::from(alignment.max(1)),
        }
    }
}

pub(crate) fn supported(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> bool {
    if !offered.contains_all(&EXTENSIONS) {
        return false;
    }
    let mut structures = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut query = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut structures)
        .push_next(&mut query);
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    structures.acceleration_structure.get() && query.ray_query.get()
}
