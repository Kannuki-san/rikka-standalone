use std::ops::Range;

use ash::vk;
use smallvec::SmallVec;

use super::addresses;
use super::list::{CommandPool, Recording, VERTEX_BUFFERS, VertexView};
use crate::gpu::{Device, Error};

const WORKED_OUT: vk::MemoryBarrier2<'static> = vk::MemoryBarrier2 {
    s_type: vk::StructureType::MEMORY_BARRIER_2,
    p_next: std::ptr::null(),
    src_stage_mask: vk::PipelineStageFlags2::COMMAND_PREPROCESS_NV,
    src_access_mask: vk::AccessFlags2::COMMAND_PREPROCESS_WRITE_NV,
    dst_stage_mask: vk::PipelineStageFlags2::DRAW_INDIRECT,
    dst_access_mask: vk::AccessFlags2::INDIRECT_COMMAND_READ,
    _marker: std::marker::PhantomData,
};

pub(super) type CommandBuffers = SmallVec<[vk::CommandBuffer; 1]>;

#[derive(Debug, Default)]
pub(super) struct Parts {
    family: u32,
    closed: CommandBuffers,
    ahead: Option<vk::CommandBuffer>,
    has_new_arguments: bool,
    open_queries: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Indices {
    pub(super) buffer: vk::Buffer,
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) kind: vk::IndexType,
}

#[derive(Debug)]
pub(super) struct Vertices {
    buffers: [vk::Buffer; VERTEX_BUFFERS],
    offsets: [u64; VERTEX_BUFFERS],
    lens: [u64; VERTEX_BUFFERS],
    strides: [u64; VERTEX_BUFFERS],
    count: usize,
}

impl Vertices {
    pub(super) fn set(&mut self, index: usize, view: Option<&VertexView>) {
        let found = view.and_then(|view| Some((view, addresses::find(view.address)?)));
        if let Some((view, (buffer, offset))) = found {
            self.buffers[index] = buffer;
            self.offsets[index] = offset;
            self.lens[index] = view.len.into();
            self.strides[index] = view.stride.into();
        } else {
            self.buffers[index] = vk::Buffer::null();
            self.offsets[index] = 0;
            self.lens[index] = vk::WHOLE_SIZE;
            self.strides[index] = 0;
        }
        self.count = self.count.max(index + 1);
    }
}

#[derive(Clone, Debug)]
pub(super) struct Positions {
    pub(super) samples: vk::SampleCountFlags,
    pub(super) grid: u32,
    pub(super) places: SmallVec<[vk::SampleLocationEXT; 16]>,
}

#[derive(Debug)]
pub(super) struct Told {
    pub(super) viewports: SmallVec<[vk::Viewport; 1]>,
    pub(super) scissors: SmallVec<[vk::Rect2D; 1]>,
    pub(super) blend_factor: [f32; 4],
    pub(super) stencil: [u32; 2],
    pub(super) depth_bounds: [f32; 2],
    pub(super) depth_bias: [f32; 3],
    pub(super) rate: (u32, [u32; 2]),
    pub(super) positions: Option<Positions>,
    pub(super) indices: Option<Indices>,
    pub(super) vertices: Vertices,
}

impl Default for Told {
    fn default() -> Self {
        Self {
            viewports: SmallVec::new(),
            scissors: SmallVec::new(),
            blend_factor: [1.0; 4],
            stencil: [0; 2],
            depth_bounds: [0.0, 1.0],
            depth_bias: [0.0; 3],
            rate: (0, [0; 2]),
            positions: None,
            indices: None,
            vertices: Vertices {
                buffers: [vk::Buffer::null(); VERTEX_BUFFERS],
                offsets: [0; VERTEX_BUFFERS],
                lens: [vk::WHOLE_SIZE; VERTEX_BUFFERS],
                strides: [0; VERTEX_BUFFERS],
                count: 0,
            },
        }
    }
}

fn begin(device: &Device, pool: &CommandPool, family: u32) -> Result<vk::CommandBuffer, Error> {
    let commands = pool.take(device, family)?;
    let information = vk::CommandBufferBeginInfo::default();
    unsafe { device.raw.begin_command_buffer(commands, &information)? };
    Ok(commands)
}

impl Recording {
    pub(super) fn begin(
        device: &'static Device,
        pool: &'static CommandPool,
        family: u32,
    ) -> Result<Self, Error> {
        let parts = Parts {
            family,
            ..Parts::default()
        };
        let recording = Self::new(device, begin(device, pool, family)?, pool, parts);
        recording.tell_factors();
        Ok(recording)
    }

    pub(super) fn buffers(&self) -> &[vk::CommandBuffer] {
        &self.parts.closed
    }

    pub(super) fn note_new_arguments(&mut self) {
        self.parts.has_new_arguments = true;
    }

    pub(super) fn note_query(&mut self, begins: bool) {
        let open = &mut self.parts.open_queries;
        *open = if begins {
            *open + 1
        } else {
            open.saturating_sub(1)
        };
    }

    pub(super) fn ahead(&mut self) -> Result<Option<vk::CommandBuffer>, Error> {
        if self.parts.has_new_arguments {
            if self.parts.open_queries > 0 {
                return Ok(None);
            }
            self.split()?;
        }
        if self.parts.ahead.is_none() {
            self.parts.ahead = Some(begin(self.device, self.pool, self.parts.family)?);
        }
        Ok(self.parts.ahead)
    }

    fn split(&mut self) -> Result<(), Error> {
        self.close_part()?;
        self.commands = begin(self.device, self.pool, self.parts.family)?;
        self.tell_again();
        Ok(())
    }

    pub(super) fn close_part(&mut self) -> Result<(), Error> {
        self.stop_drawing();
        let raw = &self.device.raw;
        if let Some(ahead) = self.parts.ahead.take() {
            let barriers = [WORKED_OUT];
            let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
            unsafe {
                raw.cmd_pipeline_barrier2(ahead, &dependency);
                raw.end_command_buffer(ahead)?;
            }
            self.parts.closed.push(ahead);
        }
        unsafe { raw.end_command_buffer(self.commands)? };
        self.parts.closed.push(self.commands);
        self.parts.has_new_arguments = false;
        Ok(())
    }

    pub(super) fn can_dispatch(&self) -> bool {
        Some(self.parts.family) != self.device.copy_family
    }

    pub(super) fn can_draw(&self) -> bool {
        self.parts.family == self.device.family
    }

    fn tell_factors(&self) {
        if !self.can_draw() {
            return;
        }
        let (raw, commands) = (&self.device.raw, self.commands);
        let [front, back] = self.told.stencil;
        let [low, high] = self.told.depth_bounds;
        unsafe {
            raw.cmd_set_blend_constants(commands, &self.told.blend_factor);
            raw.cmd_set_stencil_reference(commands, vk::StencilFaceFlags::FRONT, front);
            raw.cmd_set_stencil_reference(commands, vk::StencilFaceFlags::BACK, back);
            raw.cmd_set_depth_bounds(commands, low, high);
        }
        self.tell_rate();
        self.tell_positions();
    }

    pub(super) fn tell_positions(&self) {
        let Some(positions) = &self.device.positions else {
            return;
        };
        let told = self.told.positions.as_ref();
        unsafe {
            self.device
                .dynamic
                .cmd_set_sample_locations_enable(self.commands, told.is_some());
            if let Some(told) = told {
                let information = vk::SampleLocationsInfoEXT::default()
                    .sample_locations_per_pixel(told.samples)
                    .sample_location_grid_size(vk::Extent2D {
                        width: told.grid,
                        height: told.grid,
                    })
                    .sample_locations(&told.places);
                positions.cmd_set_sample_locations(self.commands, &information);
            }
        }
    }

    pub(super) fn tell_rate(&self) {
        let Some(rates) = &self.device.rates else {
            return;
        };
        let (rate, combiners) = self.told.rate;
        let extent = vk::Extent2D {
            width: 1 << (rate >> 2 & 3),
            height: 1 << (rate & 3),
        };
        let combiners = combiners
            .map(|combiner| vk::FragmentShadingRateCombinerOpKHR::from_raw(combiner as i32));
        unsafe {
            (rates.fp().cmd_set_fragment_shading_rate_khr)(
                self.commands,
                &raw const extent,
                &raw const combiners,
            );
        }
    }

    pub(super) fn tell_again(&mut self) {
        self.forget_bindings();
        if !self.can_draw() {
            return;
        }
        self.tell_factors();
        self.tell_depth_bias();
        let (raw, commands) = (&self.device.raw, self.commands);
        let told = &self.told;
        unsafe {
            if !told.viewports.is_empty() {
                raw.cmd_set_viewport_with_count(commands, &told.viewports);
            }
            if !told.scissors.is_empty() {
                raw.cmd_set_scissor_with_count(commands, &told.scissors);
            }
        }
        if let Some(indices) = told.indices {
            self.tell_indices(&indices);
        }
        self.tell_vertices(0..told.vertices.count);
    }

    pub(super) fn tell_indices(&self, indices: &Indices) {
        unsafe {
            self.device.maintenance5.cmd_bind_index_buffer2(
                self.commands,
                indices.buffer,
                indices.offset,
                indices.len,
                indices.kind,
            );
        }
    }

    pub(super) fn tell_vertices(&self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let vertices = &self.told.vertices;
        unsafe {
            self.device.raw.cmd_bind_vertex_buffers2(
                self.commands,
                range.start as u32,
                &vertices.buffers[range.clone()],
                &vertices.offsets[range.clone()],
                Some(&vertices.lens[range.clone()]),
                Some(&vertices.strides[range]),
            );
        }
    }
}
