mod colors;
mod store;
mod upload;

use std::sync::Arc;

use rikka_vulkan::vk;
use rustc_hash::FxHashMap;

use crate::fx::LensPush;
use crate::scene::SceneId;
use rikka_gpu::core::buffer::GpuBuffer;
use rikka_gpu::core::copies::BUFFER_MEMORY;
use rikka_gpu::core::device::RenderDevice;
use rikka_gpu::core::memory::Placement;
use rikka_gpu::core::pipeline::{Blend, CANVAS_FORMATS, Compiling, GraphicsPipelineDesc, Pipeline};
use rikka_gpu::core::runtime::Recycler;
use rikka_gpu::error::Result;

use colors::ColorTable;
use upload::{BoundBuffers, InstanceUpload};

pub(crate) use store::Store;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct PrimitivePush {
    buffers: vk::DeviceAddress,
    placement: u32,
    glass: Glass,
    target: [f32; 2],
}

const GLASS_OFFSET: u32 = std::mem::offset_of!(PrimitivePush, glass) as u32;

const NO_GLASS: u32 = u32::MAX;

const _: () = assert!(size_of::<PrimitivePush>() == 136);

const QUAD: [u16; 6] = [0, 1, 2, 2, 1, 3];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Glass {
    pub tex: u32,
    pub uv: [f32; 4],
    pub bounds: [f32; 4],
    pub lens: LensPush,
}

impl Glass {
    fn none() -> Self {
        Self {
            tex: NO_GLASS,
            ..Self::default()
        }
    }
}

pub(crate) struct PrimitivePipeline {
    device: Arc<RenderDevice>,
    pipelines: FxHashMap<vk::Format, Compiling<Pipeline>>,
    stores: FxHashMap<SceneId, Store>,
    unconfirmed: Option<SceneId>,
    quad: GpuBuffer,
    sending: InstanceUpload,
    colors: ColorTable,
    bound: BoundBuffers,
}

impl PrimitivePipeline {
    pub(crate) fn new(device: Arc<RenderDevice>) -> Result<Self> {
        let mut quad = GpuBuffer::new(
            device.clone(),
            "rikka.quad",
            size_of_val(&QUAD) as vk::DeviceSize,
            Placement::Upload,
        )?;
        quad.mapped_slice_mut()
            .expect("index memory is host-visible")[..size_of_val(&QUAD)]
            .copy_from_slice(bytemuck::cast_slice(&QUAD));

        let pipelines = CANVAS_FORMATS
            .into_iter()
            .map(|format| (format, compile(&device, format)))
            .collect();
        Ok(Self {
            bound: BoundBuffers::new(device.clone())?,
            device,
            pipelines,
            stores: FxHashMap::default(),
            unconfirmed: None,
            quad,
            sending: InstanceUpload::default(),
            colors: ColorTable::default(),
        })
    }

    pub(crate) fn trim(&mut self, recycler: &mut Recycler<'_>) {
        self.sending.shuffle.trim(recycler);
    }

    pub(crate) fn forget(&mut self, scene: SceneId) -> Option<Store> {
        self.stores.remove(&scene)
    }

    pub(crate) fn bind(
        &mut self,
        cmd: vk::CommandBuffer,
        format: vk::Format,
        buffers: vk::DeviceAddress,
        target_size: [f32; 2],
        placement: u32,
    ) -> Result<()> {
        let pipeline = self.pipeline_for(format)?;
        let push = PrimitivePush {
            buffers,
            target: target_size,
            placement,
            glass: Glass::none(),
        };
        let device = self.device.handle();
        let quad = vk::BindIndexBuffer3InfoKHR::default()
            .address_range(self.quad.whole())
            .address_flags(BUFFER_MEMORY)
            .index_type(vk::IndexType::UINT16);
        unsafe {
            device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_bind_index_buffer3(cmd, &quad);
        }
        self.device.push(cmd, 0, bytemuck::bytes_of(&push));
        Ok(())
    }

    pub(crate) fn set_glass(&self, cmd: vk::CommandBuffer, glass: Option<Glass>) {
        let push = glass.unwrap_or_else(Glass::none);
        self.device
            .push(cmd, GLASS_OFFSET, bytemuck::bytes_of(&push));
    }

    pub(crate) fn draw(&self, cmd: vk::CommandBuffer, first: u32, count: u32) {
        if count == 0 {
            return;
        }
        unsafe {
            self.device
                .handle()
                .cmd_draw_indexed(cmd, QUAD.len() as u32, count, 0, 0, first)
        };
    }

    fn pipeline_for(&mut self, format: vk::Format) -> Result<vk::Pipeline> {
        let device = &self.device;
        let compiling = self
            .pipelines
            .entry(format)
            .or_insert_with(|| compile(device, format));
        Ok(compiling.get()?.handle())
    }
}

fn compile(device: &Arc<RenderDevice>, format: vk::Format) -> Compiling<Pipeline> {
    Compiling::start(device, move |device| {
        Pipeline::build(
            device,
            "rikka.primitive",
            &GraphicsPipelineDesc {
                vertex_spv: shaders::PRIMITIVE_VERT.spirv,
                fragment_spv: shaders::PRIMITIVE_FRAG.spirv,
                color_format: format,
                blend: Blend::Premultiplied,
            },
        )
    })
}
