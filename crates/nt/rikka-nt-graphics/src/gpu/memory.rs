use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd, OwnedFd};

use rikka_vulkan::vk;
use rikka_vulkan_memory::{Allocation, Allocator, Placement, Request, Tiling};

use super::{Device, Error};
use crate::shared::Backing;

#[derive(Debug)]
pub(crate) struct Buffer {
    pub(crate) raw: vk::Buffer,
    pub(crate) address: u64,
    pub(crate) len: u64,
    pub(crate) mapped: Option<u64>,
    allocation: Option<Allocation>,
    own: vk::DeviceMemory,
    is_mapped: bool,
    is_reachable: bool,
}

#[derive(Debug)]
pub(crate) struct Image {
    pub(crate) raw: vk::Image,
    pub(crate) allocation: Option<Allocation>,
    pub(crate) dedicated: vk::DeviceMemory,
    is_reachable: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shown {
    pub(crate) address: u64,
    pub(crate) row_len: u32,
}

impl Buffer {
    pub(crate) fn new(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        location: Placement,
    ) -> Result<Self, Error> {
        Self::aligned(device, len, usage, location, 1)
    }

    pub(crate) fn reachable(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        location: Placement,
    ) -> Result<Self, Error> {
        let has_own = device.reachable.is_some() && location != Placement::Device;
        Self::with(device, len, usage, location, 1, has_own)
    }

    pub(crate) fn aligned(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        location: Placement,
        alignment: u64,
    ) -> Result<Self, Error> {
        Self::with(device, len, usage, location, alignment, false)
    }

    fn with(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        location: Placement,
        alignment: u64,
        is_reachable: bool,
    ) -> Result<Self, Error> {
        let raw = device.create_buffer(
            len.max(4),
            usage,
            vk::BufferCreateFlags::empty(),
            vk::ExternalMemoryHandleTypeFlags::empty(),
        )?;
        let mut requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        requirements.alignment = requirements.alignment.max(alignment);
        let need = Need {
            name: "buffer",
            requirements,
            location,
            tiling: Tiling::Linear,
            is_reachable,
        };
        let allocation = need
            .met(device)
            .or_else(|error| need.met_far(device, error))
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw) })?;
        let (memory, offset) = (allocation.memory(), allocation.offset());
        let mapped = allocation.mapped();
        let mut buffer = Self {
            raw,
            address: 0,
            len,
            mapped: mapped.map(|pointer| pointer.as_ptr() as u64),
            allocation: Some(allocation),
            own: vk::DeviceMemory::null(),
            is_mapped: false,
            is_reachable,
        };
        if let Err(error) = unsafe { device.raw.bind_buffer_memory(raw, memory, offset) } {
            buffer.destroy(device);
            return Err(error.into());
        }
        let at = vk::BufferDeviceAddressInfo::default().buffer(raw);
        buffer.address = unsafe { device.raw.get_buffer_device_address(&at) };
        Ok(buffer)
    }

    pub(crate) fn for_video(
        device: &Device,
        len: u64,
        profiles: &mut vk::VideoProfileListInfoKHR<'_>,
    ) -> Result<Self, Error> {
        use vk::MemoryPropertyFlags as Properties;
        let information = vk::BufferCreateInfo::default()
            .size(len)
            .usage(vk::BufferUsageFlags::VIDEO_DECODE_SRC_KHR)
            .push_next(profiles);
        let raw = unsafe { device.raw.create_buffer(&information)? };
        let requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        let wanted = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
        let fill = || -> Result<_, Error> {
            let kind = kind_of(device, requirements, wanted)?;
            let information = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(kind);
            let own = unsafe { device.mapping.allocate_memory(&information)? };
            let mapped = unsafe {
                device
                    .mapping
                    .bind_buffer_memory(raw, own, 0)
                    .and_then(|()| device.mapping.map_memory2(&whole_of(own)))
                    .inspect_err(|_| device.mapping.free_memory(own))?
            };
            Ok((own, mapped as u64))
        };
        let (own, mapped) = fill().inspect_err(|_| unsafe { device.raw.destroy_buffer(raw) })?;
        Ok(Self {
            raw,
            address: 0,
            len,
            mapped: Some(mapped),
            allocation: None,
            own,
            is_mapped: true,
            is_reachable: false,
        })
    }

    pub(crate) fn exported(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        is_mapped: bool,
    ) -> Result<(Self, Backing), Error> {
        use vk::MemoryPropertyFlags as Properties;
        let raw = device.create_buffer(len, usage, vk::BufferCreateFlags::empty(), OF_FILE)?;
        let requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        let wanted = if is_mapped {
            Properties::HOST_VISIBLE | Properties::HOST_COHERENT | Properties::HOST_CACHED
        } else {
            Properties::DEVICE_LOCAL
        };
        let kind = kind_of(device, requirements, wanted)
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw) })?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(OF_FILE);
        let len = requirements.size;
        let buffer = Self::bound(device, raw, len, kind, is_mapped, &mut export, None)?;
        match file_of(device, buffer.own) {
            Ok(file) => Ok((buffer, Backing::new(file, requirements.size, kind, false))),
            Err(error) => {
                buffer.destroy(device);
                Err(error)
            }
        }
    }

    pub(crate) fn imported(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags2,
        backing: &Backing,
    ) -> Result<Self, Error> {
        let is_mapped = device.gpu.memory.memory_types()[backing.kind as usize]
            .property_flags
            .contains(vk::MemoryPropertyFlags::HOST_CACHED);
        let file = backing.file()?;
        let raw = device.create_buffer(len, usage, vk::BufferCreateFlags::empty(), OF_FILE)?;
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(OF_FILE)
            .fd(file.as_raw_fd());
        Self::bound(
            device,
            raw,
            backing.len,
            backing.kind,
            is_mapped,
            &mut import,
            Some(file),
        )
    }

    pub(crate) fn over_program(
        device: &Device,
        address: u64,
        len: u64,
        usage: vk::BufferUsageFlags2,
    ) -> Result<Self, Error> {
        if !device.takes_program_memory {
            return Err(Error::Call(vk::Result::ERROR_EXTENSION_NOT_PRESENT));
        }
        let mut fitting = vk::MemoryHostPointerPropertiesEXT::default();
        unsafe {
            device.raw.get_memory_host_pointer_properties(
                OF_PROGRAM,
                address as *const _,
                &mut fitting,
            )?;
        }
        let raw = device.create_buffer(len, usage, vk::BufferCreateFlags::empty(), OF_PROGRAM)?;
        let mut requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        requirements.memory_type_bits &= fitting.memory_type_bits;
        let coherent = vk::MemoryPropertyFlags::HOST_COHERENT;
        let mut import = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(OF_PROGRAM)
            .host_pointer(address as *mut _);
        let kind = kind_of(device, requirements, coherent)
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw) })?;
        let buffer = Self::bound(device, raw, len, kind, false, &mut import, None)?;
        Ok(Self {
            mapped: Some(address),
            ..buffer
        })
    }

    fn bound(
        device: &Device,
        raw: vk::Buffer,
        len: u64,
        kind: u32,
        is_mapped: bool,
        sharing: &mut impl for<'a> vk::Extends<vk::MemoryAllocateInfo<'a>>,
        given: Option<OwnedFd>,
    ) -> Result<Self, Error> {
        let mut addressed =
            vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(len)
            .memory_type_index(kind)
            .push_next(&mut addressed)
            .push_next(sharing);
        let commands = &device.mapping;
        let fill = || unsafe {
            let own = allocate_taking(commands, &allocation, given)?;
            let bound = commands.bind_buffer_memory(raw, own, 0).and_then(|()| {
                is_mapped
                    .then(|| commands.map_memory2(&whole_of(own)))
                    .transpose()
            });
            bound
                .inspect_err(|_| commands.free_memory(own))
                .map(|mapped| (own, mapped))
        };
        let (own, mapped) = fill().inspect_err(|_| unsafe { commands.destroy_buffer(raw) })?;
        let at = vk::BufferDeviceAddressInfo::default().buffer(raw);
        Ok(Self {
            raw,
            address: unsafe { device.raw.get_buffer_device_address(&at) },
            len,
            mapped: mapped.map(|address| address as u64),
            allocation: None,
            own,
            is_mapped,
            is_reachable: false,
        })
    }

    pub(crate) fn memory(&self) -> Option<(vk::DeviceMemory, u64)> {
        if self.own != vk::DeviceMemory::null() {
            return Some((self.own, 0));
        }
        let allocation = self.allocation.as_ref()?;
        Some((allocation.memory(), allocation.offset()))
    }

    pub(crate) fn destroy(mut self, device: &Device) {
        unsafe {
            device.raw.destroy_buffer(self.raw);
            if self.own != vk::DeviceMemory::null() {
                if self.is_mapped {
                    let information = vk::MemoryUnmapInfo::default().memory(self.own);
                    if let Err(error) = device.mapping.unmap_memory2(&information) {
                        tracing::warn!("failed to unmap graphics memory: {error}");
                    }
                }
                device.mapping.free_memory(self.own);
            }
        }
        free(device, self.allocation.take(), self.is_reachable);
    }
}

impl Image {
    pub(crate) fn new(
        device: &Device,
        information: &vk::ImageCreateInfo<'_>,
    ) -> Result<Self, Error> {
        Self::with(device, information, Placement::Device)
    }

    pub(crate) fn shown(
        device: &Device,
        information: vk::ImageCreateInfo<'_>,
    ) -> Result<(Self, Shown), Error> {
        let information = information.tiling(vk::ImageTiling::LINEAR);
        let image = Self::with(device, &information, Placement::Readback)?;
        let whole = vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR);
        let layout = unsafe { device.raw.get_image_subresource_layout(image.raw, &whole) };
        let mapped = image.allocation.as_ref().and_then(Allocation::mapped);
        let Some(mapped) = mapped else {
            image.destroy(device);
            return Err(Error::Call(vk::Result::ERROR_MEMORY_MAP_FAILED));
        };
        let shown = Shown {
            address: mapped.as_ptr() as u64 + layout.offset,
            row_len: layout.row_pitch as u32,
        };
        Ok((image, shown))
    }

    fn with(
        device: &Device,
        information: &vk::ImageCreateInfo<'_>,
        location: Placement,
    ) -> Result<Self, Error> {
        let is_reachable = device.reachable.is_some() && location != Placement::Device;
        let raw = unsafe { device.raw.create_image(information)? };
        let requirements = unsafe { device.raw.get_image_memory_requirements(raw) };
        let need = Need {
            name: "image",
            requirements,
            location,
            tiling: match information.tiling {
                vk::ImageTiling::LINEAR => Tiling::Linear,
                _ => Tiling::Optimal,
            },
            is_reachable,
        };
        let allocation = match need.met(device) {
            Ok(allocation) => allocation,
            Err(error) => {
                let near = is_drawn_to(information)
                    .then(|| Self::near(device, raw, requirements))
                    .flatten();
                if let Some(dedicated) = near {
                    return Ok(Self {
                        raw,
                        allocation: None,
                        dedicated,
                        is_reachable: false,
                    });
                }
                need.met_far(device, error)
                    .inspect_err(|_| unsafe { device.raw.destroy_image(raw) })?
            }
        };
        let (memory, offset) = (allocation.memory(), allocation.offset());
        let image = Self {
            raw,
            allocation: Some(allocation),
            dedicated: vk::DeviceMemory::null(),
            is_reachable,
        };
        match unsafe { device.raw.bind_image_memory(raw, memory, offset) } {
            Ok(()) => Ok(image),
            Err(error) => {
                image.destroy(device);
                Err(error.into())
            }
        }
    }

    fn near(
        device: &Device,
        raw: vk::Image,
        requirements: vk::MemoryRequirements,
    ) -> Option<vk::DeviceMemory> {
        let kind = kind_of(device, requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL).ok()?;
        let mut whole = vk::MemoryDedicatedAllocateInfo::default().image(raw);
        let information = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(kind)
            .push_next(&mut whole);
        bind_own(device, raw, &information, None).ok()
    }

    pub(crate) fn exported(
        device: &Device,
        information: &vk::ImageCreateInfo<'_>,
    ) -> Result<(Self, Backing), Error> {
        let raw = create_shared(device, information)?;
        let requirements = unsafe { device.raw.get_image_memory_requirements(raw) };
        let kind = kind_of(device, requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)
            .inspect_err(|_| unsafe { device.raw.destroy_image(raw) })?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(OF_FILE);
        let len = requirements.size;
        let image = Self::bound(device, raw, len, kind, true, &mut export, None)?;
        match file_of(device, image.dedicated) {
            Ok(file) => Ok((image, Backing::new(file, requirements.size, kind, true))),
            Err(error) => {
                image.destroy(device);
                Err(error)
            }
        }
    }

    pub(crate) fn imported(
        device: &Device,
        information: &vk::ImageCreateInfo<'_>,
        backing: &Backing,
    ) -> Result<Self, Error> {
        let file = backing.file()?;
        let raw = create_shared(device, information)?;
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(OF_FILE)
            .fd(file.as_raw_fd());
        let is_whole = backing.is_whole;
        Self::bound(
            device,
            raw,
            backing.len,
            backing.kind,
            is_whole,
            &mut import,
            Some(file),
        )
    }

    fn bound(
        device: &Device,
        raw: vk::Image,
        len: u64,
        kind: u32,
        is_whole: bool,
        sharing: &mut impl for<'a> vk::Extends<vk::MemoryAllocateInfo<'a>>,
        given: Option<OwnedFd>,
    ) -> Result<Self, Error> {
        let mut whole = vk::MemoryDedicatedAllocateInfo::default().image(raw);
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(len)
            .memory_type_index(kind)
            .push_next(sharing);
        let allocation = if is_whole {
            allocation.push_next(&mut whole)
        } else {
            allocation
        };
        match bind_own(device, raw, &allocation, given) {
            Ok(dedicated) => Ok(Self {
                raw,
                allocation: None,
                dedicated,
                is_reachable: false,
            }),
            Err(error) => {
                unsafe { device.raw.destroy_image(raw) };
                Err(error.into())
            }
        }
    }

    pub(crate) fn destroy(mut self, device: &Device) {
        unsafe {
            device.raw.destroy_image(self.raw);
            device.raw.free_memory(self.dedicated);
        }
        free(device, self.allocation.take(), self.is_reachable);
    }
}

const OF_FILE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
const OF_PROGRAM: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;

fn whole_of(memory: vk::DeviceMemory) -> vk::MemoryMapInfo<'static> {
    vk::MemoryMapInfo::default()
        .memory(memory)
        .size(vk::WHOLE_SIZE)
}

fn kind_of(
    device: &Device,
    needed: vk::MemoryRequirements,
    wanted: vk::MemoryPropertyFlags,
) -> Result<u32, Error> {
    device
        .gpu
        .memory
        .find_type(needed.memory_type_bits, wanted)
        .ok_or(Error::Call(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY))
}

fn bind_own(
    device: &Device,
    image: vk::Image,
    information: &vk::MemoryAllocateInfo<'_>,
    given: Option<OwnedFd>,
) -> Result<vk::DeviceMemory, vk::Result> {
    let memory = unsafe { allocate_taking(&device.raw, information, given)? };
    unsafe {
        device
            .raw
            .bind_image_memory(image, memory, 0)
            .inspect_err(|_| device.raw.free_memory(memory))?;
    }
    Ok(memory)
}

unsafe fn allocate_taking(
    commands: &rikka_vulkan::Device,
    information: &vk::MemoryAllocateInfo<'_>,
    given: Option<OwnedFd>,
) -> Result<vk::DeviceMemory, vk::Result> {
    let memory = unsafe { commands.allocate_memory(information)? };
    let _ = given.map(IntoRawFd::into_raw_fd);
    Ok(memory)
}

fn is_drawn_to(information: &vk::ImageCreateInfo<'_>) -> bool {
    information.mip_levels == 1
        && information.usage.intersects(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::STORAGE,
        )
}

struct Need {
    name: &'static str,
    requirements: vk::MemoryRequirements,
    location: Placement,
    tiling: Tiling,
    is_reachable: bool,
}

impl Need {
    fn meet(
        &self,
        device: &Device,
        requirements: vk::MemoryRequirements,
        location: Placement,
    ) -> Result<Allocation, rikka_vulkan_memory::Error> {
        allocator_of(device, self.is_reachable).allocate(&Request {
            name: self.name,
            requirements,
            placement: location,
            tiling: self.tiling,
            owner: None,
        })
    }

    fn met(&self, device: &Device) -> Result<Allocation, rikka_vulkan_memory::Error> {
        self.meet(device, self.requirements, self.location)
    }

    fn met_far(
        &self,
        device: &Device,
        error: rikka_vulkan_memory::Error,
    ) -> Result<Allocation, rikka_vulkan_memory::Error> {
        let mut requirements = self.requirements;
        requirements.memory_type_bits &= device.gpu.far_kinds();
        let is_full = matches!(error, rikka_vulkan_memory::Error::Full);
        if !is_full || self.location != Placement::Device || requirements.memory_type_bits == 0 {
            return Err(error);
        }
        tracing::debug!(requirements.size, "graphics memory is full");
        self.meet(device, requirements, Placement::Anywhere)
    }
}

fn file_of(device: &Device, memory: vk::DeviceMemory) -> Result<OwnedFd, Error> {
    let request = vk::MemoryGetFdInfoKHR::default()
        .memory(memory)
        .handle_type(OF_FILE);
    let file = unsafe { device.raw.get_memory_fd(&request)? };
    Ok(unsafe { OwnedFd::from_raw_fd(file) })
}

fn create_shared(
    device: &Device,
    information: &vk::ImageCreateInfo<'_>,
) -> Result<vk::Image, Error> {
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(OF_FILE);
    let information = information.push_next(&mut external);
    Ok(unsafe { device.raw.create_image(&information)? })
}

fn allocator_of(device: &Device, is_reachable: bool) -> &Allocator {
    let own = device.reachable.as_ref().filter(|_| is_reachable);
    own.unwrap_or(&device.allocator)
}

fn free(device: &Device, allocation: Option<Allocation>, is_reachable: bool) {
    if let Some(allocation) = allocation {
        allocator_of(device, is_reachable).free(allocation);
    }
}
