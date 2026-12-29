use rikka_vulkan::vk;

use super::kernels::{DepthWay, Rows};
use super::{Device, EVERYTHING, Slice, range};

const TEXEL_LEN: u64 = 4;

fn row_len(copy: &vk::BufferImageCopy) -> u32 {
    match copy.buffer_row_length {
        0 => copy.image_extent.width,
        given => given,
    }
}

fn len_of(copy: &vk::BufferImageCopy) -> u64 {
    let vk::Extent3D { width, height, .. } = copy.image_extent;
    u64::from(width) * u64::from(height) * TEXEL_LEN
}

pub(crate) fn scratch_len(copies: &[vk::BufferImageCopy]) -> u64 {
    copies.iter().map(len_of).sum()
}

impl Device {
    pub(crate) fn copy_depth_out(
        &'static self,
        commands: vk::CommandBuffer,
        image: vk::Image,
        memory: vk::DeviceAddressRangeKHR,
        copies: &[vk::BufferImageCopy],
    ) {
        self.copy_from_image(commands, image, memory, copies);
        self.put_barrier(commands, EVERYTHING);
        for copy in copies {
            let vk::Extent3D { width, height, .. } = copy.image_extent;
            let rows = Rows {
                address: memory.address + copy.buffer_offset,
                row_len: row_len(copy),
            };
            self.turn_depth(commands, [rows; 2], [width, height], DepthWay::FromReal);
        }
        let for_programs = vk::MemoryBarrier2 {
            dst_stage_mask: EVERYTHING.dst_stage_mask | vk::PipelineStageFlags2::HOST,
            dst_access_mask: EVERYTHING.dst_access_mask | vk::AccessFlags2::HOST_READ,
            ..EVERYTHING
        };
        self.put_barrier(commands, for_programs);
    }

    pub(crate) fn copy_depth_in(
        &'static self,
        commands: vk::CommandBuffer,
        memory: vk::DeviceAddressRangeKHR,
        image: vk::Image,
        copies: &[vk::BufferImageCopy],
        scratch: &Slice,
    ) {
        self.put_barrier(commands, EVERYTHING);
        let mut at = 0;
        let mut turned = Vec::with_capacity(copies.len());
        for copy in copies {
            let vk::Extent3D { width, height, .. } = copy.image_extent;
            let from = Rows {
                address: memory.address + copy.buffer_offset,
                row_len: row_len(copy),
            };
            let to = Rows {
                address: scratch.address + at,
                row_len: width,
            };
            self.turn_depth(commands, [from, to], [width, height], DepthWay::ToReal);
            turned.push(vk::BufferImageCopy {
                buffer_offset: at,
                buffer_row_length: width,
                buffer_image_height: height,
                ..*copy
            });
            at += len_of(copy);
        }
        self.put_barrier(commands, EVERYTHING);
        self.copy_to_image(commands, range(scratch.address, at), image, &turned);
    }
}
