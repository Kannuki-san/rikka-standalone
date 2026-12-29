use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::Arc;

use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::drm::export::{Placement, memory_type};
use crate::drm::fence::ExportSemaphore;
use crate::drm::shared_memory::{SHARED_USAGE, SharedMemory};
use crate::error::{Error, Result};
use crate::reclaim::Deferred;

const ROW_ALIGNMENT: u32 = 256;

pub struct SharedRows {
    pub fd: OwnedFd,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub memory: Deferred<SharedMemory>,
    pub fence: Option<Deferred<ExportSemaphore>>,
}

impl SharedRows {
    pub const FOURCC: u32 = u32::from_le_bytes(*b"AB24");
}

pub fn export_rows(
    device: Arc<RenderDevice>,
    width: u32,
    height: u32,
) -> Result<(SharedMemory, OwnedFd, u32)> {
    if device.dmabuf().is_none() {
        return Err(Error::Unsupported(
            "device does not support dmabuf sharing".into(),
        ));
    }
    let stride = (width * 4).div_ceil(ROW_ALIGNMENT) * ROW_ALIGNMENT;
    let size = u64::from(stride) * u64::from(height);
    let handle = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
    let mut usage = vk::BufferUsageFlags2CreateInfo::default().usage(SHARED_USAGE);
    let mut properties = vk::ExternalBufferProperties::default();
    let query = vk::PhysicalDeviceExternalBufferInfo::default()
        .handle_type(handle)
        .push_next(&mut usage);
    unsafe {
        device
            .instance()
            .handle()
            .get_physical_device_external_buffer_properties(
                device.physical(),
                &query,
                &mut properties,
            );
    }
    if !properties
        .external_memory_properties
        .external_memory_features
        .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
    {
        return Err(Error::Unsupported(
            "device does not support dmabuf export of buffer memory".into(),
        ));
    }
    let rows = SharedMemory::new(
        &device,
        "rikka.shared.rows",
        size,
        |buffer, requirements| allocate(&device, buffer, requirements),
    )?;
    let fd_info = vk::MemoryGetFdInfoKHR::default()
        .memory(rows.memory())
        .handle_type(handle);
    let fd = unsafe { device.handle().get_memory_fd(&fd_info)? };
    Ok((rows, unsafe { OwnedFd::from_raw_fd(fd) }, stride))
}

fn allocate(
    device: &RenderDevice,
    buffer: vk::Buffer,
    requirements: vk::MemoryRequirements,
) -> Result<vk::DeviceMemory> {
    let properties = device.memory_types();
    let memory_type = memory_type(
        &properties,
        requirements.memory_type_bits,
        Placement::System,
    )
    .ok_or_else(|| Error::Unsupported("no memory type supports shared rows".into()))?;
    let mut export = vk::ExportMemoryAllocateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
    let mut flags =
        vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type)
        .push_next(&mut export)
        .push_next(&mut dedicated)
        .push_next(&mut flags);
    Ok(unsafe { device.handle().allocate_memory(&allocate)? })
}

impl std::fmt::Debug for SharedRows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedRows")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("stride", &self.stride)
            .finish_non_exhaustive()
    }
}
