use std::os::fd::BorrowedFd;
use std::sync::Arc;

use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::drm::image::{buffer_len, import_memory};
use crate::error::Result;

pub(super) const SHARED_USAGE: vk::BufferUsageFlags2 = vk::BufferUsageFlags2::TRANSFER_DST
    .union(vk::BufferUsageFlags2::STORAGE_BUFFER)
    .union(vk::BufferUsageFlags2::SHADER_DEVICE_ADDRESS);

/// Memory the device writes and other programs see as a dmabuf.
pub struct SharedMemory {
    device: Arc<RenderDevice>,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    address: vk::DeviceAddress,
    len: u64,
}

impl SharedMemory {
    pub(crate) fn import(device: &Arc<RenderDevice>, file: BorrowedFd<'_>) -> Result<Self> {
        let len = buffer_len(file)?;
        Self::new(device, "rikka.shared.imported", len, |_, requirements| {
            import_memory(device, file, requirements, None)
        })
    }

    /// A buffer in the memory `take` makes for it alone.
    pub(super) fn new(
        device: &Arc<RenderDevice>,
        name: &str,
        len: u64,
        take: impl FnOnce(vk::Buffer, vk::MemoryRequirements) -> Result<vk::DeviceMemory>,
    ) -> Result<Self> {
        let mut external = vk::ExternalMemoryBufferCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut usage = vk::BufferUsageFlags2CreateInfo::default().usage(SHARED_USAGE);
        let info = vk::BufferCreateInfo::default()
            .size(len)
            .push_next(&mut usage)
            .push_next(&mut external);
        let handle = device.handle();
        let mut shared = Self {
            device: Arc::clone(device),
            buffer: unsafe { handle.create_buffer(&info)? },
            memory: vk::DeviceMemory::null(),
            address: 0,
            len,
        };
        let buffer = shared.buffer;
        let requirements = unsafe { handle.get_buffer_memory_requirements(buffer) };
        shared.memory = take(buffer, requirements)?;
        let at = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        unsafe {
            handle.bind_buffer_memory(buffer, shared.memory, 0)?;
            shared.address = handle.get_buffer_device_address(&at);
        }
        device.set_object_name(buffer, name);
        Ok(shared)
    }

    pub(super) fn memory(&self) -> vk::DeviceMemory {
        self.memory
    }

    pub fn whole(&self) -> vk::DeviceAddressRangeKHR {
        vk::DeviceAddressRangeKHR {
            address: self.address,
            size: self.len,
        }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        unsafe {
            self.device.handle().destroy_buffer(self.buffer);
            self.device.handle().free_memory(self.memory);
        }
    }
}

impl std::fmt::Debug for SharedMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedMemory")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
