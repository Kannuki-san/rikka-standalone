use std::ops::Range;

use rikka_vulkan::vk;
use smallvec::SmallVec;

use super::Device;

pub(crate) const ADDRESS_FLAGS: vk::AddressCommandFlagsKHR =
    vk::AddressCommandFlagsKHR::UNKNOWN_STORAGE_BUFFER_USAGE
        .union(vk::AddressCommandFlagsKHR::UNKNOWN_TRANSFORM_FEEDBACK_BUFFER_USAGE);

const WORD_LEN: u64 = size_of::<u32>() as u64;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Drawing {
    Vertices,
    Indices,
    Meshes,
}

impl Drawing {
    fn command_len(self) -> u64 {
        let len = match self {
            Self::Vertices => size_of::<vk::DrawIndirectCommand>(),
            Self::Indices => size_of::<vk::DrawIndexedIndirectCommand>(),
            Self::Meshes => size_of::<vk::DrawMeshTasksIndirectCommandEXT>(),
        };
        len as u64
    }
}

pub(crate) fn range(address: u64, size: u64) -> vk::DeviceAddressRangeKHR {
    vk::DeviceAddressRangeKHR { address, size }
}

fn range_or_null(address: u64, size: u64) -> vk::DeviceAddressRangeKHR {
    range(if size == 0 { 0 } else { address }, size)
}

pub(crate) fn memory_copy(from: u64, to: u64, len: u64) -> vk::DeviceMemoryCopyKHR<'static> {
    vk::DeviceMemoryCopyKHR::default()
        .src_range(range(from, len))
        .src_flags(ADDRESS_FLAGS)
        .dst_range(range(to, len))
        .dst_flags(ADDRESS_FLAGS)
}

pub(crate) fn vertex_binding(
    address: u64,
    len: u64,
    stride: Option<u64>,
) -> vk::BindVertexBuffer3InfoKHR<'static> {
    let range = range_or_null(address, len);
    vk::BindVertexBuffer3InfoKHR::default()
        .set_stride(stride.is_some())
        .address_range(vk::StridedDeviceAddressRangeKHR {
            address: range.address,
            size: range.size,
            stride: stride.map_or(0, |stride| stride.min(range.size)),
        })
        .address_flags(ADDRESS_FLAGS)
}

pub(crate) fn capture_range(
    address: u64,
    len: u64,
) -> vk::BindTransformFeedbackBuffer2InfoEXT<'static> {
    vk::BindTransformFeedbackBuffer2InfoEXT::default()
        .address_range(range_or_null(address, len))
        .address_flags(ADDRESS_FLAGS)
}

pub(crate) fn capture_counter(address: u64) -> vk::BindTransformFeedbackBuffer2InfoEXT<'static> {
    capture_range(address, if address == 0 { 0 } else { WORD_LEN })
}

fn image_regions(
    memory: vk::DeviceAddressRangeKHR,
    copies: &[vk::BufferImageCopy],
) -> SmallVec<[vk::DeviceMemoryImageCopyKHR<'static>; 2]> {
    let region = |copy: &vk::BufferImageCopy| {
        let size = memory.size.saturating_sub(copy.buffer_offset);
        vk::DeviceMemoryImageCopyKHR::default()
            .address_range(range(memory.address + copy.buffer_offset, size))
            .address_flags(ADDRESS_FLAGS)
            .address_row_length(copy.buffer_row_length)
            .address_image_height(copy.buffer_image_height)
            .image_subresource(copy.image_subresource)
            .image_layout(vk::ImageLayout::GENERAL)
            .image_offset(copy.image_offset)
            .image_extent(copy.image_extent)
    };
    copies.iter().map(region).collect()
}

impl Device {
    pub(crate) fn copy(
        &self,
        commands: vk::CommandBuffer,
        regions: &[vk::DeviceMemoryCopyKHR<'_>],
    ) {
        let information = vk::CopyDeviceMemoryInfoKHR::default().regions(regions);
        unsafe { self.raw.cmd_copy_memory(commands, &information) };
    }

    pub(crate) fn fill(&self, commands: vk::CommandBuffer, address: u64, len: u64, word: u32) {
        let range = range(address, len);
        unsafe {
            self.raw
                .cmd_fill_memory(commands, &range, ADDRESS_FLAGS, word);
        }
    }

    pub(crate) fn update(&self, commands: vk::CommandBuffer, address: u64, bytes: &[u8]) {
        let range = range(address, bytes.len() as u64);
        unsafe {
            self.raw
                .cmd_update_memory(commands, &range, ADDRESS_FLAGS, bytes);
        }
    }

    pub(crate) fn copy_to_image(
        &self,
        commands: vk::CommandBuffer,
        memory: vk::DeviceAddressRangeKHR,
        image: vk::Image,
        copies: &[vk::BufferImageCopy],
    ) {
        let regions = image_regions(memory, copies);
        let information = vk::CopyDeviceMemoryImageInfoKHR::default()
            .image(image)
            .regions(&regions);
        unsafe { self.raw.cmd_copy_memory_to_image(commands, &information) };
    }

    pub(crate) fn copy_from_image(
        &self,
        commands: vk::CommandBuffer,
        image: vk::Image,
        memory: vk::DeviceAddressRangeKHR,
        copies: &[vk::BufferImageCopy],
    ) {
        let regions = image_regions(memory, copies);
        let information = vk::CopyDeviceMemoryImageInfoKHR::default()
            .image(image)
            .regions(&regions);
        unsafe { self.raw.cmd_copy_image_to_memory(commands, &information) };
    }

    pub(crate) fn copy_queries(
        &self,
        commands: vk::CommandBuffer,
        (pool, queries): (vk::QueryPool, Range<u32>),
        (to, stride, result_len): (u64, u64, u64),
        flags: vk::QueryResultFlags,
    ) {
        let count = queries.end - queries.start;
        if count == 0 {
            return;
        }
        let stride = if count == 1 { result_len } else { stride };
        let results = vk::StridedDeviceAddressRangeKHR {
            address: to,
            size: u64::from(count - 1) * stride + result_len,
            stride,
        };
        unsafe {
            self.raw.cmd_copy_query_pool_results_to_memory(
                commands,
                pool,
                queries.start,
                count,
                &results,
                ADDRESS_FLAGS,
                flags,
            );
        }
    }

    pub(crate) fn draw_indirect(
        &self,
        commands: vk::CommandBuffer,
        drawing: Drawing,
        (arguments, stride): (u64, u32),
        most: u32,
        count: Option<u64>,
    ) {
        if most == 0 {
            return;
        }
        let command_len = drawing.command_len();
        let stride = if most == 1 {
            command_len
        } else {
            u64::from(stride)
        };
        let arguments = vk::StridedDeviceAddressRangeKHR {
            address: arguments,
            size: u64::from(most - 1) * stride + command_len,
            stride,
        };
        let raw = &self.raw;
        if let Some(count) = count {
            let information = vk::DrawIndirectCount2InfoKHR::default()
                .address_range(arguments)
                .address_flags(ADDRESS_FLAGS)
                .count_address_range(range(count, WORD_LEN))
                .count_address_flags(ADDRESS_FLAGS)
                .max_draw_count(most);
            unsafe {
                match drawing {
                    Drawing::Vertices => raw.cmd_draw_indirect_count2(commands, &information),
                    Drawing::Indices => {
                        raw.cmd_draw_indexed_indirect_count2(commands, &information)
                    }
                    Drawing::Meshes => {
                        raw.cmd_draw_mesh_tasks_indirect_count2(commands, &information);
                    }
                }
            }
        } else {
            let information = vk::DrawIndirect2InfoKHR::default()
                .address_range(arguments)
                .address_flags(ADDRESS_FLAGS)
                .draw_count(most);
            unsafe {
                match drawing {
                    Drawing::Vertices => raw.cmd_draw_indirect2(commands, &information),
                    Drawing::Indices => raw.cmd_draw_indexed_indirect2(commands, &information),
                    Drawing::Meshes => raw.cmd_draw_mesh_tasks_indirect2(commands, &information),
                }
            }
        }
    }

    pub(crate) fn dispatch_indirect(&self, commands: vk::CommandBuffer, arguments: u64) {
        let len = size_of::<vk::DispatchIndirectCommand>() as u64;
        let information = vk::DispatchIndirect2InfoKHR::default()
            .address_range(range(arguments, len))
            .address_flags(ADDRESS_FLAGS);
        unsafe { self.raw.cmd_dispatch_indirect2(commands, &information) };
    }

    pub(crate) fn bind_indices(
        &self,
        commands: vk::CommandBuffer,
        address: u64,
        len: u64,
        kind: vk::IndexType,
    ) {
        let information = vk::BindIndexBuffer3InfoKHR::default()
            .address_range(range_or_null(address, len))
            .address_flags(ADDRESS_FLAGS)
            .index_type(kind);
        unsafe { self.raw.cmd_bind_index_buffer3(commands, &information) };
    }

    pub(crate) fn bind_vertices(
        &self,
        commands: vk::CommandBuffer,
        first: u32,
        bindings: &[vk::BindVertexBuffer3InfoKHR<'_>],
    ) {
        unsafe {
            self.raw.cmd_bind_vertex_buffers3(commands, first, bindings);
        }
    }

    pub(crate) fn begin_condition(
        &self,
        commands: vk::CommandBuffer,
        address: u64,
        flags: vk::ConditionalRenderingFlagsEXT,
    ) {
        let information = vk::ConditionalRenderingBeginInfo2EXT::default()
            .address_range(range(address, WORD_LEN))
            .address_flags(ADDRESS_FLAGS)
            .flags(flags);
        unsafe {
            self.raw
                .cmd_begin_conditional_rendering2(commands, &information);
        }
    }

    pub(crate) fn draw_captured(
        &self,
        commands: vk::CommandBuffer,
        counter: u64,
        (offset, stride): (u32, u32),
    ) {
        let counter = capture_counter(counter);
        unsafe {
            self.raw
                .cmd_draw_indirect_byte_count2(commands, 1, 0, &counter, offset, stride);
        }
    }
}
