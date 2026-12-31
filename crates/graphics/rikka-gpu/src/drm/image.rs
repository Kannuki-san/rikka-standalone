use std::os::fd::{AsRawFd, BorrowedFd, IntoRawFd};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use rikka_dmabuf_placement::{Memory, Placement};
use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::core::image::{GpuImage, ImageMemory, PartialImage};
use crate::drm::format::{
    DRM_FORMAT_MOD_INVALID, ImportUse, ModifierProperties, READABLE_RENDER_USE, RENDER_USE,
    SAMPLE_USE, TextureFormat, TextureLayout, modifier_properties, mutable_flags, vk_format,
};
use crate::error::{Error, Result};
use crate::texture::packed::texel_bytes;

pub(crate) const MAX_PLANES: usize = 4;

pub(crate) const PLANE_ASPECTS: [vk::ImageAspectFlags; 3] = [
    vk::ImageAspectFlags::PLANE_0,
    vk::ImageAspectFlags::PLANE_1,
    vk::ImageAspectFlags::PLANE_2,
];

#[derive(Clone, Copy, Debug)]
pub struct DmabufPlane<'a> {
    pub offset: u32,
    pub stride: u32,
    pub fd: BorrowedFd<'a>,
}

#[derive(Clone, Copy, Debug)]
pub struct DmabufSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: &'a [DmabufPlane<'a>],
}

impl<'a> DmabufSpec<'a> {
    pub(crate) fn explicit(
        &self,
        device: &RenderDevice,
        first_plane: vk::Format,
    ) -> Result<DmabufSpec<'a>> {
        if self.modifier != DRM_FORMAT_MOD_INVALID {
            return Ok(*self);
        }
        self.validate()?;
        let resolver = device.implicit_modifiers().ok_or_else(|| {
            Error::Unsupported("device cannot resolve implicit dmabuf modifiers".into())
        })?;
        let bytes_per_pixel = texel_bytes(first_plane)
            .ok_or_else(|| Error::Unsupported(format!("no texel size for {first_plane:?}")))?;
        let modifier = resolver
            .resolve(self.planes[0].fd, bytes_per_pixel)
            .map_err(|error| {
                Error::Unsupported(format!(
                    "failed to resolve the implicit modifier of DRM format {:#010x}: {error}",
                    self.fourcc
                ))
            })?;
        Ok(DmabufSpec { modifier, ..*self })
    }

    fn validate(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::Invalid(format!(
                "dmabuf size {}x{} is empty",
                self.width, self.height
            )));
        }
        if self.planes.is_empty() || self.planes.len() > MAX_PLANES {
            return Err(Error::Invalid(format!(
                "dmabuf has {} planes, expected 1 to {MAX_PLANES}",
                self.planes.len()
            )));
        }
        Ok(())
    }

    pub(crate) fn extent(&self) -> vk::Extent2D {
        vk::Extent2D {
            width: self.width,
            height: self.height,
        }
    }

    pub(crate) fn check_import(
        &self,
        device: &RenderDevice,
        format: vk::Format,
        purpose: ImportUse,
        views: &[vk::Format],
    ) -> Result<ModifierProperties> {
        self.validate()?;
        if device.dmabuf().is_none() {
            return Err(Error::Unsupported(
                "device does not support dmabuf import".into(),
            ));
        }
        let properties = modifier_properties(
            device.instance(),
            device.physical(),
            format,
            self.modifier,
            purpose,
            views,
        )
        .ok_or_else(|| {
            Error::Unsupported(format!(
                "device cannot import DRM format {:#010x} with modifier {:#018x} for {:?}",
                self.fourcc, self.modifier, purpose.usage
            ))
        })?;
        if properties.planes as usize != self.planes.len() {
            return Err(Error::Invalid(format!(
                "modifier {:#018x} gives DRM format {:#010x} {} planes, got {}",
                self.modifier,
                self.fourcc,
                properties.planes,
                self.planes.len()
            )));
        }
        let largest = properties.max_extent;
        if self.width > largest.width || self.height > largest.height {
            return Err(Error::Invalid(format!(
                "dmabuf size {}x{} exceeds the device import limit of {}x{}",
                self.width, self.height, largest.width, largest.height
            )));
        }
        if !self.is_disjoint(&properties) {
            self.check_one_buffer()?;
        }
        Ok(properties)
    }

    pub(crate) fn is_disjoint(&self, properties: &ModifierProperties) -> bool {
        self.planes.len() > 1 && properties.disjoint
    }

    fn check_one_buffer(&self) -> Result<()> {
        let Some((first, rest)) = self.planes.split_first() else {
            return Ok(());
        };
        if rest.is_empty() {
            return Ok(());
        }
        let buffer = buffer_identity(first.fd)?;
        for plane in rest {
            if buffer_identity(plane.fd)? != buffer {
                return Err(Error::Invalid(
                    "dmabuf planes use separate buffers but the layout is not disjoint".into(),
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn buffer_len(fd: BorrowedFd<'_>) -> Result<u64> {
    let len = unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_END) };
    u64::try_from(len).map_err(|_| {
        let err = std::io::Error::last_os_error();
        Error::Invalid(format!("failed to measure dmabuf: {err}"))
    })
}

fn buffer_identity(fd: BorrowedFd<'_>) -> Result<(u64, u64)> {
    let file = std::fs::File::from(
        fd.try_clone_to_owned()
            .map_err(|err| Error::Invalid(format!("failed to duplicate dmabuf fd: {err}")))?,
    );
    let metadata = file
        .metadata()
        .map_err(|err| Error::Invalid(format!("failed to stat dmabuf fd: {err}")))?;
    Ok((metadata.dev(), metadata.ino()))
}

pub fn import_render(device: Arc<RenderDevice>, spec: &DmabufSpec<'_>) -> Result<(GpuImage, bool)> {
    let format = vk_format(spec.fourcc).ok_or_else(|| {
        Error::Unsupported(format!("unsupported DRM format {:#010x}", spec.fourcc))
    })?;
    let spec = &spec.explicit(&device, format)?;
    let readable = spec
        .check_import(&device, format, READABLE_RENDER_USE, &[])
        .is_ok();
    let purpose = match readable {
        true => READABLE_RENDER_USE,
        false => RENDER_USE,
    };
    let image = import_single(
        device,
        spec,
        format,
        purpose,
        vk::ComponentMapping::default(),
        "rikka.dmabuf.render",
    )?;
    Ok((image, readable))
}

pub(crate) fn import_color(
    device: Arc<RenderDevice>,
    spec: &DmabufSpec<'_>,
    format: TextureFormat,
) -> Result<GpuImage> {
    let TextureLayout::Color { opaque } = format.layout else {
        return Err(Error::Invalid(
            "planar dmabuf cannot be sampled as a single image".into(),
        ));
    };
    let components = if opaque {
        vk::ComponentMapping::default().a(vk::ComponentSwizzle::ONE)
    } else {
        vk::ComponentMapping::default()
    };
    let spec = &spec.explicit(&device, format.first_plane())?;
    import_single(
        device,
        spec,
        format.image,
        SAMPLE_USE,
        components,
        "rikka.dmabuf.texture",
    )
}

fn import_single(
    device: Arc<RenderDevice>,
    spec: &DmabufSpec<'_>,
    format: vk::Format,
    purpose: ImportUse,
    components: vk::ComponentMapping,
    name: &str,
) -> Result<GpuImage> {
    spec.check_import(&device, format, purpose, &[])?;
    let (image, places) = create_placed(&device, spec, format, purpose.usage, &[], Memory::Shared)?;
    device.set_object_name(image, name);
    let mut partial = PartialImage::new(&device, image);
    let memory = bind_shared(&device, image, spec.planes, &places[0])?;
    partial.bound(ImageMemory::Imported(memory));
    GpuImage::finish_with(
        &device,
        partial,
        format,
        spec.extent(),
        components,
        purpose.usage,
    )
}

pub(crate) fn bind_shared(
    device: &RenderDevice,
    image: vk::Image,
    planes: &[DmabufPlane<'_>],
    place: &Place,
) -> Result<vk::DeviceMemory> {
    let is_covered = match planes {
        [plane] => plane.offset == 0,
        planes => planes
            .iter()
            .all(|plane| u64::from(plane.offset) < place.needs.size),
    };
    let memory = import_memory(
        device,
        planes[0].fd,
        place.needs,
        is_covered.then_some(image),
    )?;
    let bound = unsafe {
        device
            .handle()
            .bind_image_memory(image, memory, place.offset)
    };
    if let Err(err) = bound {
        unsafe { device.handle().free_memory(memory) };
        return Err(err.into());
    }
    Ok(memory)
}

pub(crate) struct Place {
    pub needs: vk::MemoryRequirements,
    pub offset: u64,
}

pub(crate) fn create_placed(
    device: &RenderDevice,
    spec: &DmabufSpec<'_>,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
    view_formats: &[vk::Format],
    memory: Memory,
) -> Result<(vk::Image, Vec<Place>)> {
    let offsets: Vec<u32> = spec.planes.iter().map(|plane| plane.offset).collect();
    let create = |placement: &Placement| -> Result<(vk::Image, Vec<Place>)> {
        let image = create_image(
            device,
            spec,
            &placement.planes,
            format,
            usage,
            view_formats,
            memory,
        )?;
        let places = placement
            .bindings
            .iter()
            .enumerate()
            .map(|(binding, &offset)| {
                let aspect = match memory {
                    Memory::Shared => None,
                    Memory::Disjoint => Some(PLANE_ASPECTS[binding]),
                };
                Place {
                    needs: memory_needs(device, image, aspect),
                    offset,
                }
            })
            .collect();
        Ok((image, places))
    };

    let (image, places) = create(&Placement::at_planes(&offsets, memory))?;
    if places
        .iter()
        .all(|place| place.offset.is_multiple_of(place.needs.alignment))
    {
        return Ok((image, places));
    }
    unsafe { device.handle().destroy_image(image) };
    create(&Placement::at_buffer_start(&offsets, memory))
}

fn memory_needs(
    device: &RenderDevice,
    image: vk::Image,
    plane: Option<vk::ImageAspectFlags>,
) -> vk::MemoryRequirements {
    let mut plane_info =
        vk::ImagePlaneMemoryRequirementsInfo::default().plane_aspect(plane.unwrap_or_default());
    let mut info = vk::ImageMemoryRequirementsInfo2::default().image(image);
    if plane.is_some() {
        info = info.push_next(&mut plane_info);
    }
    let mut requirements = vk::MemoryRequirements2::default();
    unsafe {
        device
            .handle()
            .get_image_memory_requirements2(&info, &mut requirements);
    }
    requirements.memory_requirements
}

fn create_image(
    device: &RenderDevice,
    spec: &DmabufSpec<'_>,
    plane_offsets: &[u64],
    format: vk::Format,
    usage: vk::ImageUsageFlags,
    view_formats: &[vk::Format],
    memory: Memory,
) -> Result<vk::Image> {
    let plane_layouts: Vec<vk::SubresourceLayout> = spec
        .planes
        .iter()
        .zip(plane_offsets)
        .map(|(plane, &offset)| vk::SubresourceLayout {
            offset,
            size: 0,
            row_pitch: plane.stride as u64,
            array_pitch: 0,
            depth_pitch: 0,
        })
        .collect();

    let mut flags = mutable_flags(view_formats);
    if memory == Memory::Disjoint {
        flags |= vk::ImageCreateFlags::DISJOINT;
    }

    let mut modifier_info = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(spec.modifier)
        .plane_layouts(&plane_layouts);
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut list = vk::ImageFormatListCreateInfo::default().view_formats(view_formats);
    let mut info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(format)
        .extent(vk::Extent3D {
            width: spec.width,
            height: spec.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(usage)
        .flags(flags)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut external)
        .push_next(&mut modifier_info);
    if !view_formats.is_empty() {
        info = info.push_next(&mut list);
    }

    Ok(unsafe { device.handle().create_image(&info)? })
}

pub(crate) fn import_memory(
    device: &RenderDevice,
    fd: BorrowedFd<'_>,
    requirements: vk::MemoryRequirements,
    dedicated: Option<vk::Image>,
) -> Result<vk::DeviceMemory> {
    if device.dmabuf().is_none() {
        return Err(Error::Unsupported(
            "device does not support dmabuf import".into(),
        ));
    }

    let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
    unsafe {
        device.handle().get_memory_fd_properties(
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            fd.as_raw_fd(),
            &mut fd_properties,
        )?;
    }
    let usable = requirements.memory_type_bits & fd_properties.memory_type_bits;
    let memory_type = (usable != 0)
        .then(|| usable.trailing_zeros())
        .ok_or_else(|| Error::Unsupported("no memory type supports this dmabuf".into()))?;

    let size = match dedicated {
        Some(_) => requirements.size,
        None => requirements.size.max(buffer_len(fd)?),
    };
    let duplicate = fd
        .try_clone_to_owned()
        .map_err(|err| Error::Invalid(format!("failed to duplicate dmabuf fd: {err}")))?;
    let mut import = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(duplicate.as_raw_fd());
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default();
    let mut flags =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let mut allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(size)
        .memory_type_index(memory_type)
        .push_next(&mut import);
    match dedicated {
        Some(image) => {
            dedicated_info = dedicated_info.image(image);
            allocate = allocate.push_next(&mut dedicated_info);
        }
        None => allocate = allocate.push_next(&mut flags),
    }

    let memory = unsafe { device.handle().allocate_memory(&allocate)? };
    let _ = duplicate.into_raw_fd();
    Ok(memory)
}
