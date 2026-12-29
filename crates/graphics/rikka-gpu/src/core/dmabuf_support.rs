use rikka_vulkan::{Instance, vk};
use vk::Extension;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrmNodeIds {
    pub primary: Option<(u32, u32)>,
    pub render: Option<(u32, u32)>,
}

impl DrmNodeIds {
    pub fn matches(&self, node: (u32, u32)) -> bool {
        self.primary == Some(node) || self.render == Some(node)
    }
}

const MEMORY_EXTENSIONS: [Extension; 4] = [
    Extension::KhrExternalMemoryFd,
    Extension::ExtExternalMemoryDmaBuf,
    Extension::ExtImageDrmFormatModifier,
    Extension::ExtQueueFamilyForeign,
];

#[derive(Clone, Debug)]
pub struct DmabufSupport {
    pub(crate) extensions: vk::ExtensionSet,
    pub sync_file_export: bool,
    pub sync_file_import: bool,
}

pub(crate) fn probe(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> Option<DmabufSupport> {
    if !offered.contains_all(&MEMORY_EXTENSIONS) {
        return None;
    }

    let features = match offered.contains(Extension::KhrExternalSemaphoreFd) {
        true => sync_file_features(instance, physical),
        false => vk::ExternalSemaphoreFeatureFlags::empty(),
    };
    let sync_file_export = features.contains(vk::ExternalSemaphoreFeatureFlags::EXPORTABLE);
    let sync_file_import = features.contains(vk::ExternalSemaphoreFeatureFlags::IMPORTABLE);

    let mut extensions = vk::ExtensionSet::from_iter(MEMORY_EXTENSIONS);
    if sync_file_export || sync_file_import {
        extensions.insert(Extension::KhrExternalSemaphoreFd);
    }

    Some(DmabufSupport {
        extensions,
        sync_file_export,
        sync_file_import,
    })
}

fn sync_file_features(
    instance: &Instance,
    physical: vk::PhysicalDevice,
) -> vk::ExternalSemaphoreFeatureFlags {
    let info = vk::PhysicalDeviceExternalSemaphoreInfo::default()
        .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
    let mut properties = vk::ExternalSemaphoreProperties::default();
    unsafe {
        instance.get_physical_device_external_semaphore_properties(
            physical,
            &info,
            &mut properties,
        );
    }
    properties.external_semaphore_features
}

pub(crate) fn drm_nodes(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> Option<DrmNodeIds> {
    if !offered.contains(Extension::ExtPhysicalDeviceDrm) {
        return None;
    }

    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    unsafe {
        instance.get_physical_device_properties2(physical, &mut properties);
    }

    Some(DrmNodeIds {
        primary: drm
            .has_primary
            .get()
            .then_some((drm.primary_major as u32, drm.primary_minor as u32)),
        render: drm
            .has_render
            .get()
            .then_some((drm.render_major as u32, drm.render_minor as u32)),
    })
}
