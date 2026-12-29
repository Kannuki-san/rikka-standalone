use std::mem::ManuallyDrop;
use std::sync::Arc;

use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::core::memory::{BoundBuffer, Placement};
use crate::error::Result;

/// What every buffer may be used for; none of it costs anything on the
/// devices this runs on.
const USAGE: vk::BufferUsageFlags2 = vk::BufferUsageFlags2::SHADER_DEVICE_ADDRESS
    .union(vk::BufferUsageFlags2::STORAGE_BUFFER)
    .union(vk::BufferUsageFlags2::INDEX_BUFFER)
    .union(vk::BufferUsageFlags2::INDIRECT_BUFFER)
    .union(vk::BufferUsageFlags2::TRANSFER_SRC)
    .union(vk::BufferUsageFlags2::TRANSFER_DST);

const TRACED_USAGE: vk::BufferUsageFlags2 =
    vk::BufferUsageFlags2::ACCELERATION_STRUCTURE_STORAGE_KHR
        .union(vk::BufferUsageFlags2::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR);

/// Memory shaders and commands reach by its address.
pub struct GpuBuffer {
    device: Arc<RenderDevice>,
    bound: ManuallyDrop<BoundBuffer>,
    size: vk::DeviceSize,
}

impl GpuBuffer {
    pub fn new(
        device: Arc<RenderDevice>,
        name: &str,
        size: vk::DeviceSize,
        placement: Placement,
    ) -> Result<Self> {
        Self::shared(device, name, size, placement, None)
    }

    pub(crate) fn staging(
        device: Arc<RenderDevice>,
        name: &str,
        size: vk::DeviceSize,
    ) -> Result<Self> {
        Self::new(device, name, size, Placement::Staging)
    }

    /// A buffer the queues of several families may use at once.
    pub(crate) fn shared(
        device: Arc<RenderDevice>,
        name: &str,
        size: vk::DeviceSize,
        placement: Placement,
        shared_by: Option<[u32; 2]>,
    ) -> Result<Self> {
        let families = shared_by.unwrap_or_default();
        let traced = TRACED_USAGE.when(device.ray_tracing().is_some());
        let mut usage = vk::BufferUsageFlags2CreateInfo::default().usage(USAGE | traced);
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .push_next(&mut usage);
        let info = match shared_by {
            Some(_) => info
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&families),
            None => info,
        };
        let bound = device.memory().create_buffer(name, &info, placement)?;
        device.set_object_name(bound.handle, name);
        Ok(Self {
            device,
            bound: ManuallyDrop::new(bound),
            size,
        })
    }

    pub fn size(&self) -> vk::DeviceSize {
        self.size
    }

    pub fn address(&self) -> vk::DeviceAddress {
        self.bound.address
    }

    /// All of the buffer.
    pub fn whole(&self) -> vk::DeviceAddressRangeKHR {
        vk::DeviceAddressRangeKHR {
            address: self.address(),
            size: self.size,
        }
    }

    pub fn mapped_slice(&self) -> Option<&[u8]> {
        self.bound.allocation.bytes()
    }

    pub fn mapped_slice_mut(&mut self) -> Option<&mut [u8]> {
        self.bound.allocation.bytes_mut()
    }
}

impl Drop for GpuBuffer {
    fn drop(&mut self) {
        unsafe {
            let bound = ManuallyDrop::take(&mut self.bound);
            self.device.memory().destroy_buffer(bound);
        }
    }
}

impl std::fmt::Debug for GpuBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuBuffer").finish_non_exhaustive()
    }
}
