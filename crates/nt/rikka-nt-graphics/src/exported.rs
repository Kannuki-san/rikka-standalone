use std::os::fd::{FromRawFd as _, OwnedFd};
use std::path::PathBuf;

use ash::vk;
use rikka_nt_shared::Descriptor;

/// The device images are made on.
#[derive(Clone, Copy)]
pub struct Maker<'a> {
    pub raw: &'a ash::Device,
    pub memory_fd: &'a ash::khr::external_memory_fd::Device,
    pub modifiers: &'a ash::ext::image_drm_format_modifier::Device,
    pub memory_types: &'a vk::PhysicalDeviceMemoryProperties,
}

impl std::fmt::Debug for Maker<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Maker").finish_non_exhaustive()
    }
}

/// What an image is to be like.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    pub extent: vk::Extent2D,
    pub format: vk::Format,
    pub layer_count: u32,
    pub usage: vk::ImageUsageFlags,
    pub flags: vk::ImageCreateFlags,
    /// Other formats it is seen as.
    pub view_formats: &'a [vk::Format],
    /// The ways its memory may be laid out.
    pub modifiers: &'a [u64],
}

/// An image whose memory others have as well.
#[derive(Debug)]
pub struct ExportedImage {
    pub image: vk::Image,
    memory: vk::DeviceMemory,
}

/// The memory of an image as others get it.
#[derive(Debug)]
pub struct ImageMemory {
    pub file: Descriptor,
    pub modifier: u64,
    /// Offset and stride of each plane.
    pub planes: Vec<(u32, u32)>,
}

impl Maker<'_> {
    /// Makes an image in memory the display can read.
    ///
    /// # Errors
    ///
    /// Fails when the driver cannot make such an image.
    pub fn image(&self, wanted: &Wanted<'_>) -> Result<(ExportedImage, ImageMemory), vk::Result> {
        let raw = self.raw;
        let handle = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(handle);
        let mut list = vk::ImageDrmFormatModifierListCreateInfoEXT::default()
            .drm_format_modifiers(wanted.modifiers);
        let mut formats =
            vk::ImageFormatListCreateInfo::default().view_formats(wanted.view_formats);
        let mut information = vk::ImageCreateInfo::default()
            .flags(wanted.flags)
            .image_type(vk::ImageType::TYPE_2D)
            .format(wanted.format)
            .extent(wanted.extent.into())
            .mip_levels(1)
            .array_layers(wanted.layer_count)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(wanted.usage)
            .push_next(&mut external)
            .push_next(&mut list);
        if !wanted.view_formats.is_empty() {
            information = information.push_next(&mut formats);
        }
        let image = unsafe { raw.create_image(&information, None)? };
        self.fill(image, handle)
            .inspect_err(|_| unsafe { raw.destroy_image(image, None) })
    }

    fn fill(
        &self,
        image: vk::Image,
        handle: vk::ExternalMemoryHandleTypeFlags,
    ) -> Result<(ExportedImage, ImageMemory), vk::Result> {
        let raw = self.raw;
        let requirements = unsafe { raw.get_image_memory_requirements(image) };
        let kind = self
            .memory_types
            .memory_types
            .iter()
            .enumerate()
            .position(|(index, kind)| {
                requirements.memory_type_bits & 1 << index != 0
                    && kind
                        .property_flags
                        .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })
            .ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(handle);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(kind as u32)
            .push_next(&mut export)
            .push_next(&mut dedicated);
        let memory = unsafe { raw.allocate_memory(&allocation, None)? };
        self.describe(image, memory, handle)
            .inspect_err(|_| unsafe { raw.free_memory(memory, None) })
    }

    fn describe(
        &self,
        image: vk::Image,
        memory: vk::DeviceMemory,
        handle: vk::ExternalMemoryHandleTypeFlags,
    ) -> Result<(ExportedImage, ImageMemory), vk::Result> {
        unsafe { self.raw.bind_image_memory(image, memory, 0)? };
        let request = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(handle);
        let file = unsafe { OwnedFd::from_raw_fd(self.memory_fd.get_memory_fd(&request)?) };
        let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
        unsafe {
            self.modifiers
                .get_image_drm_format_modifier_properties(image, &mut chosen)?;
        }
        let plane =
            vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::MEMORY_PLANE_0_EXT);
        let layout = unsafe { self.raw.get_image_subresource_layout(image, plane) };
        let shared = ImageMemory {
            file: file.into(),
            modifier: chosen.drm_format_modifier,
            planes: vec![(layout.offset as u32, layout.row_pitch as u32)],
        };
        Ok((ExportedImage { image, memory }, shared))
    }
}

impl ExportedImage {
    /// Frees the image on the device it was made on, which must be done with
    /// it.
    pub fn destroy(&self, raw: &ash::Device) {
        unsafe {
            raw.destroy_image(self.image, None);
            raw.free_memory(self.memory, None);
        }
    }
}

/// The ways the processor can lay an image of a format out so that it can be
/// used as needed.
#[must_use]
pub fn modifiers_of(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    format: vk::Format,
    needed: vk::FormatFeatureFlags,
) -> Vec<u64> {
    let query = |list: &mut vk::DrmFormatModifierPropertiesListEXT| {
        let mut properties = vk::FormatProperties2::default().push_next(list);
        unsafe {
            instance.get_physical_device_format_properties2(physical, format, &mut properties);
        }
    };
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
    query(&mut list);
    let mut found = vec![
        vk::DrmFormatModifierPropertiesEXT::default();
        list.drm_format_modifier_count as usize
    ];
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
        .drm_format_modifier_properties(&mut found);
    query(&mut list);
    found
        .iter()
        .filter(|one| one.drm_format_modifier_plane_count == 1)
        .filter(|one| one.drm_format_modifier_tiling_features.contains(needed))
        .map(|one| one.drm_format_modifier)
        .collect()
}

/// The file of a processor's render node.
#[must_use]
pub fn render_node_of(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Option<PathBuf> {
    const NODES: &str = "/sys/dev/char";
    let mut nodes = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut nodes);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    if nodes.has_render == vk::FALSE {
        return None;
    }
    let link = format!("{NODES}/{}:{}", nodes.render_major, nodes.render_minor);
    let name = std::fs::canonicalize(link).ok()?;
    Some(PathBuf::from("/dev/dri").join(name.file_name()?))
}
