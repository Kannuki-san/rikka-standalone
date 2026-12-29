use std::sync::Arc;

use rikka_vulkan::vk;

use crate::error::Result;
use rikka_gpu::core::buffer::GpuBuffer;
use rikka_gpu::core::copies::BUFFER_MEMORY;
use rikka_gpu::core::device::RenderDevice;
use rikka_gpu::core::memory::Placement;

pub(crate) struct Structure {
    device: Arc<RenderDevice>,
    buffer: GpuBuffer,
    pub handle: vk::AccelerationStructureKHR,
    pub address: vk::DeviceAddress,
}

impl Structure {
    pub(crate) fn new(
        device: &Arc<RenderDevice>,
        name: &str,
        ty: vk::AccelerationStructureTypeKHR,
        size: vk::DeviceSize,
    ) -> Result<Self> {
        let buffer = GpuBuffer::new(device.clone(), name, size, Placement::Device)?;
        let info = vk::AccelerationStructureCreateInfo2KHR::default()
            .address_range(buffer.whole())
            .address_flags(BUFFER_MEMORY)
            .ty(ty);
        let handle = unsafe { device.handle().create_acceleration_structure2(&info)? };
        device.set_object_name(handle, name);
        let address = unsafe {
            device.handle().get_acceleration_structure_device_address(
                &vk::AccelerationStructureDeviceAddressInfoKHR::default()
                    .acceleration_structure(handle),
            )
        };
        Ok(Self {
            device: device.clone(),
            buffer,
            handle,
            address,
        })
    }

    pub(crate) fn size(&self) -> vk::DeviceSize {
        self.buffer.size()
    }
}

impl Drop for Structure {
    fn drop(&mut self) {
        unsafe {
            self.device
                .handle()
                .destroy_acceleration_structure(self.handle)
        };
    }
}
