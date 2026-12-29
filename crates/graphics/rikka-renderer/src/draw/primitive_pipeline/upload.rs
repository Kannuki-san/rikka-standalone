use std::sync::Arc;
use std::time::Instant;

use rikka_colorimetry::BlendSpace;
use rikka_vulkan::vk;

use crate::draw::batcher::Upload;
use crate::draw::instance::GpuInstance;
use crate::draw::shuffle::Shuffle;
use crate::renderer::Colors;
use crate::scene::Viewer;
use rikka_gpu::core::barrier::MemoryAccess;
use rikka_gpu::core::buffer::GpuBuffer;
use rikka_gpu::core::device::RenderDevice;
use rikka_gpu::core::frame::MAX_FRAMES_IN_FLIGHT;
use rikka_gpu::core::frame_ctx::GpuFrameCtx;
use rikka_gpu::core::memory::Placement;
use rikka_gpu::core::staging::GatheredCopy;
use rikka_gpu::error::Result;

use super::PrimitivePipeline;
use super::store::{Store, refresh};

const BINDINGS: usize = 9;

type Addresses = [vk::DeviceAddress; BINDINGS];

/// Where the shaders of each frame find the buffers of set 1.
pub(super) struct BoundBuffers {
    table: GpuBuffer,
    written: [Addresses; MAX_FRAMES_IN_FLIGHT],
}

impl BoundBuffers {
    pub(super) fn new(device: Arc<RenderDevice>) -> Result<Self> {
        let size = size_of::<[Addresses; MAX_FRAMES_IN_FLIGHT]>() as vk::DeviceSize;
        Ok(Self {
            table: GpuBuffer::new(device, "rikka.scene_buffers", size, Placement::Upload)?,
            written: [[0; BINDINGS]; MAX_FRAMES_IN_FLIGHT],
        })
    }

    fn bind(&mut self, frame_slot: usize, addresses: Addresses) -> vk::DeviceAddress {
        let at = frame_slot * size_of::<Addresses>();
        if self.written[frame_slot] != addresses {
            self.table
                .mapped_slice_mut()
                .expect("the table of buffers is host-visible")[at..at + size_of::<Addresses>()]
                .copy_from_slice(bytemuck::cast_slice(&addresses));
            self.written[frame_slot] = addresses;
        }
        self.table.address() + at as vk::DeviceSize
    }
}

pub(crate) struct UploadStats {
    pub buffers: vk::DeviceAddress,
    pub bytes: usize,
    pub instances: usize,
}

#[derive(Default)]
pub(super) struct InstanceUpload {
    gathered: Vec<GatheredCopy>,
    pub(super) spans: Vec<(u32, u32)>,
    staged: Vec<vk::DeviceMemoryCopyKHR<'static>>,
    pub(super) shuffle: Shuffle,
}

pub(super) fn send<T: bytemuck::Pod>(
    ctx: &mut GpuFrameCtx<'_>,
    sending: &mut InstanceUpload,
    data: &[T],
    buffer: &GpuBuffer,
    in_use: bool,
) -> Result<usize> {
    let InstanceUpload {
        gathered,
        spans,
        staged,
        ..
    } = sending;
    spans.sort_unstable();
    gathered.clear();
    staged.clear();
    let stride = size_of::<T>() as vk::DeviceSize;
    let mut spans = spans.iter().copied().filter(|(from, to)| from < to);
    let Some(mut open) = spans.next() else {
        return Ok(0);
    };
    let mut sent = 0;
    let mut take = |(from, to): (u32, u32)| {
        let size = vk::DeviceSize::from(to - from) * stride;
        let from = vk::DeviceSize::from(from) * stride;
        gathered.push(GatheredCopy {
            from,
            to: buffer.address() + from,
            size,
        });
        sent += size as usize;
    };
    for (from, to) in spans {
        match from <= open.1 {
            true => open.1 = open.1.max(to),
            false => take(std::mem::replace(&mut open, (from, to))),
        }
    }
    take(open);

    ctx.staging
        .stage_gathered(bytemuck::cast_slice(data), gathered, staged)?;
    let copied = MemoryAccess::new(
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_WRITE,
    );
    let readers = vk::PipelineStageFlags2::VERTEX_SHADER;
    ctx.begin_pass("rikka.instances");
    if in_use {
        ctx.memory_barrier(MemoryAccess::new(readers, vk::AccessFlags2::NONE), copied);
    }
    ctx.device.copy_memory(ctx.cmd, staged);
    ctx.memory_barrier(
        copied,
        MemoryAccess::new(readers, vk::AccessFlags2::SHADER_STORAGE_READ),
    );
    ctx.end_pass();
    Ok(sent)
}

impl PrimitivePipeline {
    pub(crate) fn upload(
        &mut self,
        ctx: &mut GpuFrameCtx<'_>,
        upload: &Upload<'_>,
        curves: vk::DeviceAddress,
        viewer: Viewer,
        (colors, space): (&Colors, &BlendSpace),
        now: Instant,
    ) -> Result<UploadStats> {
        self.unconfirmed = Some(upload.scene);
        self.release_idle_stores(ctx, now);

        let store = self
            .stores
            .entry(upload.scene)
            .or_insert_with(|| Store::new(now));
        store.last_used = now;
        let (instance_buffer, instance_bytes) = refresh(
            &self.device,
            ctx,
            &mut self.sending,
            &mut store.instances,
            "rikka.instances",
            &upload.instances,
        )?;
        let (group_buffer, group_bytes) =
            store
                .groups
                .refresh(&self.device, ctx, "rikka.groups", &upload.groups)?;
        let (clip_buffer, clip_bytes) =
            store
                .clips
                .refresh(&self.device, ctx, "rikka.group_clips", &upload.clips)?;
        let (shown_buffer, shown_bytes) = match viewer {
            Viewer::Screen => {
                store
                    .shown
                    .refresh(&self.device, ctx, "rikka.shown", &upload.shown)?
            }
            Viewer::Capture => {
                store
                    .captured
                    .refresh(&self.device, ctx, "rikka.captured", &upload.captured)?
            }
        };
        let (move_buffer, move_bytes) =
            store
                .moves
                .refresh(&self.device, ctx, "rikka.moves", &upload.moves)?;
        let (extra_buffer, extra_bytes) =
            store
                .extras
                .refresh(&self.device, ctx, "rikka.node_clips", &upload.extras)?;
        let (paint_buffer, paint_bytes) =
            store
                .paints
                .refresh(&self.device, ctx, "rikka.node_paints", &upload.paints)?;
        let conversions = self.colors.bind(&self.device, ctx, colors, space)?;

        let addresses = [
            instance_buffer,
            group_buffer,
            shown_buffer,
            clip_buffer,
            curves,
            move_buffer,
            conversions,
            extra_buffer,
            paint_buffer,
        ];
        Ok(UploadStats {
            buffers: self.bound.bind(ctx.frame_slot, addresses),
            bytes: instance_bytes
                + group_bytes
                + clip_bytes
                + shown_bytes
                + move_bytes
                + extra_bytes
                + paint_bytes,
            instances: instance_bytes / size_of::<GpuInstance>(),
        })
    }

    pub(crate) fn revert_uploads(&mut self) {
        if let Some(scene) = self.unconfirmed.take()
            && let Some(store) = self.stores.get_mut(&scene)
        {
            if let Some(buffer_slot) = &mut store.instances {
                buffer_slot.epoch = 0;
            }
            store.groups.reset_epochs();
            store.clips.reset_epochs();
            store.shown.reset_epochs();
            store.captured.reset_epochs();
            store.moves.reset_epochs();
            store.extras.reset_epochs();
            store.paints.reset_epochs();
        }
    }
}
