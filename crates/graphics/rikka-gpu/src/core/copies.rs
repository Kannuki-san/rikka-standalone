use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::core::image::color_subresource_layers;

/// What holds for the memory of every buffer commands reach by address.
pub const BUFFER_MEMORY: vk::AddressCommandFlagsKHR =
    vk::AddressCommandFlagsKHR::FULLY_BOUND.union(vk::AddressCommandFlagsKHR::STORAGE_BUFFER_USAGE);

/// A copy of `size` bytes from one address to another.
pub fn memory_copy(
    from: vk::DeviceAddress,
    to: vk::DeviceAddress,
    size: vk::DeviceSize,
) -> vk::DeviceMemoryCopyKHR<'static> {
    let range = |address| vk::DeviceAddressRangeKHR { address, size };
    vk::DeviceMemoryCopyKHR::default()
        .src_range(range(from))
        .src_flags(BUFFER_MEMORY)
        .dst_range(range(to))
        .dst_flags(BUFFER_MEMORY)
}

/// The rows of an area of an image that lie close together in `memory`.
pub fn image_rows(
    memory: vk::DeviceAddressRangeKHR,
    offset: [u32; 2],
    extent: [u32; 2],
) -> vk::DeviceMemoryImageCopyKHR<'static> {
    vk::DeviceMemoryImageCopyKHR::default()
        .address_range(memory)
        .address_flags(BUFFER_MEMORY)
        .image_subresource(color_subresource_layers())
        .image_layout(vk::ImageLayout::GENERAL)
        .image_offset(vk::Offset3D {
            x: offset[0].cast_signed(),
            y: offset[1].cast_signed(),
            z: 0,
        })
        .image_extent(vk::Extent3D {
            width: extent[0],
            height: extent[1],
            depth: 1,
        })
}

impl RenderDevice {
    pub fn copy_memory(&self, cmd: vk::CommandBuffer, copies: &[vk::DeviceMemoryCopyKHR<'_>]) {
        let info = vk::CopyDeviceMemoryInfoKHR::default().regions(copies);
        unsafe { self.handle().cmd_copy_memory(cmd, &info) };
    }

    pub fn fill_memory(
        &self,
        cmd: vk::CommandBuffer,
        memory: &vk::DeviceAddressRangeKHR,
        value: u32,
    ) {
        unsafe {
            self.handle()
                .cmd_fill_memory(cmd, memory, BUFFER_MEMORY, value)
        };
    }

    pub fn copy_rows_to_image(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        rows: &[vk::DeviceMemoryImageCopyKHR<'_>],
    ) {
        let info = vk::CopyDeviceMemoryImageInfoKHR::default()
            .image(image)
            .regions(rows);
        unsafe { self.handle().cmd_copy_memory_to_image(cmd, &info) };
    }

    pub fn copy_image_to_rows(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        rows: &[vk::DeviceMemoryImageCopyKHR<'_>],
    ) {
        let info = vk::CopyDeviceMemoryImageInfoKHR::default()
            .image(image)
            .regions(rows);
        unsafe { self.handle().cmd_copy_image_to_memory(cmd, &info) };
    }

    /// Dispatches as many groups as the three numbers at `counts` say.
    pub fn dispatch_indirect(&self, cmd: vk::CommandBuffer, counts: vk::DeviceAddress) {
        let info = vk::DispatchIndirect2InfoKHR::default()
            .address_range(vk::DeviceAddressRangeKHR {
                address: counts,
                size: size_of::<vk::DispatchIndirectCommand>() as u64,
            })
            .address_flags(BUFFER_MEMORY);
        unsafe { self.handle().cmd_dispatch_indirect2(cmd, &info) };
    }
}
