use std::sync::Arc;

use rikka_sync::{Condvar, Mutex};
use rikka_vulkan::vk;

use crate::gpu::Timeline;

#[derive(Clone, Debug)]
pub(super) struct Read {
    pub(super) timeline: Arc<Timeline>,
    pub(super) count: u64,
}

#[derive(Debug, Default)]
pub(super) struct Release {
    last: Mutex<Option<Option<Read>>>,
    known: Condvar,
}

impl Release {
    fn note(&self, read: Option<Read>) {
        self.last.lock().get_or_insert(read);
        self.known.notify_all();
    }

    pub(super) fn last(&self) -> Option<Read> {
        let mut last = self.last.lock();
        loop {
            match &*last {
                Some(read) => break read.clone(),
                None => last = self.known.wait(last),
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reading(pub(super) Arc<Release>);

impl Reading {
    pub(crate) fn after(&self, timeline: &Arc<Timeline>, count: u64) {
        self.0.note(Some(Read {
            timeline: timeline.clone(),
            count,
        }));
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.note(None);
    }
}

#[derive(Debug)]
pub(crate) struct Decoded {
    pub(super) image: vk::Image,
    pub(super) layer: u32,
    pub(super) size: [u32; 2],
    pub(super) layout: vk::ImageLayout,
    pub(crate) ready: (vk::Semaphore, u64),
    pub(crate) release: Reading,
}

impl Decoded {
    pub(crate) fn copy_to(
        &self,
        raw: &rikka_vulkan::Device,
        commands: vk::CommandBuffer,
        to: vk::Image,
        (level, layer): (u32, u32),
        room: [u32; 2],
    ) {
        const COPIED: vk::ImageLayout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
        self.turn(raw, commands, self.layout, COPIED);
        let layers = |aspect, level, layer| {
            vk::ImageSubresourceLayers::default()
                .aspect_mask(aspect)
                .mip_level(level)
                .base_array_layer(layer)
                .layer_count(1)
        };
        let [width, height] = [0, 1].map(|axis| self.size[axis].min(room[axis]));
        let planes = [
            (vk::ImageAspectFlags::PLANE_0, 1),
            (vk::ImageAspectFlags::PLANE_1, 2),
        ];
        let copies = planes.map(|(aspect, step)| {
            vk::ImageCopy::default()
                .src_subresource(layers(aspect, 0, self.layer))
                .dst_subresource(layers(aspect, level, layer))
                .extent(vk::Extent3D {
                    width: width.div_ceil(step),
                    height: height.div_ceil(step),
                    depth: 1,
                })
        });
        let general = vk::ImageLayout::GENERAL;
        unsafe {
            raw.cmd_copy_image(commands, self.image, COPIED, to, general, &copies);
        }
        self.turn(raw, commands, COPIED, self.layout);
    }

    fn turn(
        &self,
        raw: &rikka_vulkan::Device,
        commands: vk::CommandBuffer,
        from: vk::ImageLayout,
        to: vk::ImageLayout,
    ) {
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .base_array_layer(self.layer)
            .layer_count(1);
        let barriers = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ)
            .old_layout(from)
            .new_layout(to)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.image)
            .subresource_range(range)];
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&barriers);
        unsafe { raw.cmd_pipeline_barrier2(commands, &dependency) };
    }
}
