use std::os::fd::{FromRawFd as _, IntoRawFd as _, OwnedFd};

use ash::vk;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme, Allocator};
use gpu_allocator::{AllocationError, MemoryLocation};
use rikka_sync::Mutex;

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
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
    ) -> Result<Self, Error> {
        Self::aligned(device, len, usage, location, 1)
    }

    pub(crate) fn reachable(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
    ) -> Result<Self, Error> {
        let has_own = device.reachable.is_some() && location != MemoryLocation::GpuOnly;
        Self::with(device, len, usage, location, 1, has_own)
    }

    pub(crate) fn aligned(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
        alignment: u64,
    ) -> Result<Self, Error> {
        Self::with(device, len, usage, location, alignment, false)
    }

    fn with(
        device: &Device,
        len: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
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
            is_linear: true,
            is_reachable,
        };
        let allocation = need
            .met(device)
            .or_else(|error| need.met_far(device, error))
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw, None) })?;
        let (memory, offset) = (unsafe { allocation.memory() }, allocation.offset());
        let mapped = allocation.mapped_ptr();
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
        let raw = unsafe { device.raw.create_buffer(&information, None)? };
        let requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        let wanted = Properties::HOST_VISIBLE | Properties::HOST_COHERENT;
        let fill = || -> Result<_, Error> {
            let kind = kind_of(device, requirements, wanted)?;
            let information = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(kind);
            let own = unsafe { device.mapping.allocate_memory(&information, None)? };
            let flags = vk::MemoryMapFlags::empty();
            let mapped = unsafe {
                device
                    .mapping
                    .bind_buffer_memory(raw, own, 0)
                    .and_then(|()| device.mapping.map_memory(own, 0, vk::WHOLE_SIZE, flags))
                    .inspect_err(|_| device.mapping.free_memory(own, None))?
            };
            Ok((own, mapped as u64))
        };
        let (own, mapped) =
            fill().inspect_err(|_| unsafe { device.raw.destroy_buffer(raw, None) })?;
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
        usage: vk::BufferUsageFlags,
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
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw, None) })?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(OF_FILE);
        let buffer = Self::bound(device, raw, requirements.size, kind, is_mapped, &mut export)?;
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
        usage: vk::BufferUsageFlags,
        backing: &Backing,
    ) -> Result<Self, Error> {
        let is_mapped = device.gpu.memory.memory_types[backing.kind as usize]
            .property_flags
            .contains(vk::MemoryPropertyFlags::HOST_CACHED);
        let file = backing.file()?;
        let raw = device.create_buffer(len, usage, vk::BufferCreateFlags::empty(), OF_FILE)?;
        let file = file.into_raw_fd();
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(OF_FILE)
            .fd(file);
        Self::bound(
            device,
            raw,
            backing.len,
            backing.kind,
            is_mapped,
            &mut import,
        )
        .inspect_err(|_| drop(unsafe { OwnedFd::from_raw_fd(file) }))
    }

    pub(crate) fn over_program(
        device: &Device,
        address: u64,
        len: u64,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, Error> {
        let unsupported = Error::Call(vk::Result::ERROR_EXTENSION_NOT_PRESENT);
        let commands = device.program_memory.as_ref().ok_or(unsupported)?;
        let mut fitting = vk::MemoryHostPointerPropertiesEXT::default();
        unsafe {
            (commands.fp().get_memory_host_pointer_properties_ext)(
                commands.device(),
                OF_PROGRAM,
                address as *const _,
                &mut fitting,
            )
            .result()?;
        }
        let raw = device.create_buffer(len, usage, vk::BufferCreateFlags::empty(), OF_PROGRAM)?;
        let mut requirements = unsafe { device.raw.get_buffer_memory_requirements(raw) };
        requirements.memory_type_bits &= fitting.memory_type_bits;
        let coherent = vk::MemoryPropertyFlags::HOST_COHERENT;
        let mut import = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(OF_PROGRAM)
            .host_pointer(address as *mut _);
        let kind = kind_of(device, requirements, coherent)
            .inspect_err(|_| unsafe { device.raw.destroy_buffer(raw, None) })?;
        let buffer = Self::bound(device, raw, len, kind, false, &mut import)?;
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
        sharing: &mut impl vk::ExtendsMemoryAllocateInfo,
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
            let own = commands.allocate_memory(&allocation, None)?;
            let bound = commands.bind_buffer_memory(raw, own, 0).and_then(|()| {
                let flags = vk::MemoryMapFlags::empty();
                is_mapped
                    .then(|| commands.map_memory(own, 0, vk::WHOLE_SIZE, flags))
                    .transpose()
            });
            bound
                .inspect_err(|_| commands.free_memory(own, None))
                .map(|mapped| (own, mapped))
        };
        let (own, mapped) =
            fill().inspect_err(|_| unsafe { commands.destroy_buffer(raw, None) })?;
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
        Some((unsafe { allocation.memory() }, allocation.offset()))
    }

    pub(crate) fn destroy(mut self, device: &Device) {
        unsafe {
            device.raw.destroy_buffer(self.raw, None);
            if self.own != vk::DeviceMemory::null() {
                if self.is_mapped {
                    device.mapping.unmap_memory(self.own);
                }
                device.mapping.free_memory(self.own, None);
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
        Self::with(device, information, MemoryLocation::GpuOnly)
    }

    pub(crate) fn shown(
        device: &Device,
        information: vk::ImageCreateInfo<'_>,
    ) -> Result<(Self, Shown), Error> {
        let information = information.tiling(vk::ImageTiling::LINEAR);
        let image = Self::with(device, &information, MemoryLocation::GpuToCpu)?;
        let whole = vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::COLOR);
        let layout = unsafe { device.raw.get_image_subresource_layout(image.raw, whole) };
        let mapped = image.allocation.as_ref().and_then(Allocation::mapped_ptr);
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
        location: MemoryLocation,
    ) -> Result<Self, Error> {
        let is_reachable = device.reachable.is_some() && location != MemoryLocation::GpuOnly;
        let raw = unsafe { device.raw.create_image(information, None)? };
        let requirements = unsafe { device.raw.get_image_memory_requirements(raw) };
        let need = Need {
            name: "image",
            requirements,
            location,
            is_linear: information.tiling == vk::ImageTiling::LINEAR,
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
                    .inspect_err(|_| unsafe { device.raw.destroy_image(raw, None) })?
            }
        };
        let (memory, offset) = (unsafe { allocation.memory() }, allocation.offset());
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
        bind_own(device, raw, &information).ok()
    }

    pub(crate) fn exported(
        device: &Device,
        information: &vk::ImageCreateInfo<'_>,
    ) -> Result<(Self, Backing), Error> {
        let raw = create_shared(device, information)?;
        let requirements = unsafe { device.raw.get_image_memory_requirements(raw) };
        let kind = kind_of(device, requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)
            .inspect_err(|_| unsafe { device.raw.destroy_image(raw, None) })?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(OF_FILE);
        let image = Self::bound(device, raw, requirements.size, kind, true, &mut export)?;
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
        let file = file.into_raw_fd();
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(OF_FILE)
            .fd(file);
        let is_whole = backing.is_whole;
        Self::bound(
            device,
            raw,
            backing.len,
            backing.kind,
            is_whole,
            &mut import,
        )
        .inspect_err(|_| drop(unsafe { OwnedFd::from_raw_fd(file) }))
    }

    fn bound(
        device: &Device,
        raw: vk::Image,
        len: u64,
        kind: u32,
        is_whole: bool,
        sharing: &mut impl vk::ExtendsMemoryAllocateInfo,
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
        match bind_own(device, raw, &allocation) {
            Ok(dedicated) => Ok(Self {
                raw,
                allocation: None,
                dedicated,
                is_reachable: false,
            }),
            Err(error) => {
                unsafe { device.raw.destroy_image(raw, None) };
                Err(error.into())
            }
        }
    }

    pub(crate) fn destroy(mut self, device: &Device) {
        unsafe {
            device.raw.destroy_image(self.raw, None);
            device.raw.free_memory(self.dedicated, None);
        }
        free(device, self.allocation.take(), self.is_reachable);
    }
}

const OF_FILE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
const OF_PROGRAM: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;

fn kind_of(
    device: &Device,
    needed: vk::MemoryRequirements,
    wanted: vk::MemoryPropertyFlags,
) -> Result<u32, Error> {
    device
        .memory_kind(needed.memory_type_bits, wanted)
        .ok_or(Error::Call(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY))
}

fn bind_own(
    device: &Device,
    image: vk::Image,
    information: &vk::MemoryAllocateInfo<'_>,
) -> Result<vk::DeviceMemory, vk::Result> {
    let memory = unsafe { device.raw.allocate_memory(information, None)? };
    unsafe {
        device
            .raw
            .bind_image_memory(image, memory, 0)
            .inspect_err(|_| device.raw.free_memory(memory, None))?;
    }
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
    location: MemoryLocation,
    is_linear: bool,
    is_reachable: bool,
}

impl Need {
    fn meet(
        &self,
        device: &Device,
        requirements: vk::MemoryRequirements,
        location: MemoryLocation,
    ) -> Result<Allocation, AllocationError> {
        allocator_of(device, self.is_reachable)
            .lock()
            .allocate(&AllocationCreateDesc {
                name: self.name,
                requirements,
                location,
                linear: self.is_linear,
                allocation_scheme: AllocationScheme::GpuAllocatorManaged,
            })
    }

    fn met(&self, device: &Device) -> Result<Allocation, AllocationError> {
        self.meet(device, self.requirements, self.location)
    }

    fn met_far(
        &self,
        device: &Device,
        error: AllocationError,
    ) -> Result<Allocation, AllocationError> {
        let mut requirements = self.requirements;
        requirements.memory_type_bits &= device.gpu.far_kinds();
        let is_full = matches!(error, AllocationError::OutOfMemory);
        if !is_full
            || self.location != MemoryLocation::GpuOnly
            || requirements.memory_type_bits == 0
        {
            return Err(error);
        }
        tracing::debug!(requirements.size, "graphics memory is full");
        self.meet(device, requirements, MemoryLocation::Unknown)
    }
}

fn file_of(device: &Device, memory: vk::DeviceMemory) -> Result<OwnedFd, Error> {
    let request = vk::MemoryGetFdInfoKHR::default()
        .memory(memory)
        .handle_type(OF_FILE);
    let file = unsafe { device.memory_fd.get_memory_fd(&request)? };
    Ok(unsafe { OwnedFd::from_raw_fd(file) })
}

fn create_shared(
    device: &Device,
    information: &vk::ImageCreateInfo<'_>,
) -> Result<vk::Image, Error> {
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(OF_FILE);
    let information = information.push_next(&mut external);
    Ok(unsafe { device.raw.create_image(&information, None)? })
}

fn allocator_of(device: &Device, is_reachable: bool) -> &Mutex<Allocator> {
    let own = device.reachable.as_ref().filter(|_| is_reachable);
    own.unwrap_or(&device.allocator)
}

fn free(device: &Device, allocation: Option<Allocation>, is_reachable: bool) {
    if let Some(allocation) = allocation
        && let Err(error) = allocator_of(device, is_reachable).lock().free(allocation)
    {
        tracing::warn!("failed to free graphics memory: {error}");
    }
}
