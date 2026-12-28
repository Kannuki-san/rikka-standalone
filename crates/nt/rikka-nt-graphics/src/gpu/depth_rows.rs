use ash::vk;

use super::kernels::{DepthWay, Rows};
use super::{Device, EVERYTHING, Slice};

const TEXEL_LEN: u64 = 4;
const GENERAL: vk::ImageLayout = vk::ImageLayout::GENERAL;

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
    fn put_barrier(&self, commands: vk::CommandBuffer, barrier: vk::MemoryBarrier2<'_>) {
        let barriers = [barrier];
        let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
        unsafe { self.raw.cmd_pipeline_barrier2(commands, &dependency) };
    }

    fn start_of(&self, buffer: vk::Buffer) -> u64 {
        let at = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        unsafe { self.raw.get_buffer_device_address(&at) }
    }

    pub(crate) fn copy_depth_out(
        &'static self,
        commands: vk::CommandBuffer,
        image: vk::Image,
        buffer: vk::Buffer,
        copies: &[vk::BufferImageCopy],
    ) {
        unsafe {
            self.raw
                .cmd_copy_image_to_buffer(commands, image, GENERAL, buffer, copies);
        }
        self.put_barrier(commands, EVERYTHING);
        let start = self.start_of(buffer);
        for copy in copies {
            let vk::Extent3D { width, height, .. } = copy.image_extent;
            let rows = Rows {
                address: start + copy.buffer_offset,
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
        buffer: vk::Buffer,
        image: vk::Image,
        copies: &[vk::BufferImageCopy],
        scratch: &Slice,
    ) {
        self.put_barrier(commands, EVERYTHING);
        let start = self.start_of(buffer);
        let mut at = 0;
        let mut turned = Vec::with_capacity(copies.len());
        for copy in copies {
            let vk::Extent3D { width, height, .. } = copy.image_extent;
            let from = Rows {
                address: start + copy.buffer_offset,
                row_len: row_len(copy),
            };
            let to = Rows {
                address: scratch.address + at,
                row_len: width,
            };
            self.turn_depth(commands, [from, to], [width, height], DepthWay::ToReal);
            turned.push(vk::BufferImageCopy {
                buffer_offset: scratch.offset + at,
                buffer_row_length: width,
                buffer_image_height: height,
                ..*copy
            });
            at += len_of(copy);
        }
        self.put_barrier(commands, EVERYTHING);
        unsafe {
            self.raw
                .cmd_copy_buffer_to_image(commands, scratch.buffer, image, GENERAL, &turned);
        }
    }
}
