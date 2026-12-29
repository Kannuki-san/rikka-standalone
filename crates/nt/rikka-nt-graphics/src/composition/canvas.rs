use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_sync::{Condvar, Mutex};
use rikka_vulkan::vk;

use crate::gpu::{Device, Error, Image, Timeline, volume_of};
use crate::swapchain::{COLOR, GENERAL};

#[derive(Debug)]
struct Sheet {
    image: Image,
    view: vk::ImageView,
    format: vk::Format,
    extent: vk::Extent2D,
}

#[derive(Debug, Default)]
struct LastUse(Option<(Arc<Timeline>, u64)>);

impl LastUse {
    fn note(&mut self, timeline: &Arc<Timeline>, count: u64) {
        self.0 = Some((timeline.clone(), count));
    }

    fn wait(&mut self) {
        if let Some((timeline, count)) = self.0.take() {
            timeline.wait(count);
        }
    }
}

#[derive(Debug, Default)]
struct State {
    sheet: Option<Sheet>,
    read: LastUse,
    written: LastUse,
    arrived: u64,
}

#[derive(Debug, Default)]
pub(super) struct Canvas {
    state: Mutex<State>,
    changed: Condvar,
    announced: AtomicU64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Contents {
    pub(super) image: vk::Image,
    pub(super) format: vk::Format,
    pub(super) extent: [u32; 2],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Original {
    pub(crate) image: vk::Image,
    pub(crate) layer: u32,
    pub(crate) format: vk::Format,
    pub(crate) extent: vk::Extent2D,
}

impl Sheet {
    fn new(device: &Device, original: &Original) -> Result<Self, Error> {
        let information = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(original.format)
            .extent(volume_of(original.extent))
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST);
        let image = Image::new(device, &information)?;
        let information = vk::ImageViewCreateInfo::default()
            .image(image.raw)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(original.format)
            .subresource_range(COLOR);
        let view = unsafe { device.raw.create_image_view(&information)? };
        Ok(Self {
            image,
            view,
            format: original.format,
            extent: original.extent,
        })
    }

    fn destroy(self, device: &Device) {
        unsafe { device.raw.destroy_image_view(self.view) };
        self.image.destroy(device);
    }
}

impl State {
    fn drop_sheet(&mut self, device: &Device) {
        if let Some(sheet) = self.sheet.take() {
            self.read.wait();
            self.written.wait();
            sheet.destroy(device);
        }
    }
}

impl Canvas {
    pub(super) fn announce(&self) -> u64 {
        self.announced.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub(super) fn announced(&self) -> u64 {
        self.announced.load(Ordering::Acquire)
    }

    pub(super) fn copy(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        original: &Original,
        [left, top, right, bottom]: [i32; 4],
    ) -> Result<(), Error> {
        let mut state = self.state.lock();
        let fits =
            |sheet: &Sheet| (sheet.format, sheet.extent) == (original.format, original.extent);
        let is_fresh = !state.sheet.as_ref().is_some_and(fits);
        if is_fresh {
            state.drop_sheet(device);
            state.sheet = Some(Sheet::new(device, original)?);
        }
        let Some(sheet) = &state.sheet else {
            return Ok(());
        };
        let everything = vk::PipelineStageFlags2::ALL_COMMANDS;
        let barrier = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(everything)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(if is_fresh {
                vk::ImageLayout::UNDEFINED
            } else {
                GENERAL
            })
            .new_layout(GENERAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(sheet.image.raw)
            .subresource_range(COLOR);
        let barriers = [barrier];
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&barriers);
        unsafe { device.raw.cmd_pipeline_barrier2(commands, &dependency) };
        let corner = vk::Offset3D {
            x: left.max(0),
            y: top.max(0),
            z: 0,
        };
        let most = [original.extent.width as i32, original.extent.height as i32];
        let (width, height) = (
            right.min(most[0]) - corner.x,
            bottom.min(most[1]) - corner.y,
        );
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let copies = [vk::ImageCopy {
            src_subresource: layers.base_array_layer(original.layer),
            src_offset: corner,
            dst_subresource: layers,
            dst_offset: corner,
            extent: vk::Extent3D {
                width: width as u32,
                height: height as u32,
                depth: 1,
            },
        }];
        unsafe {
            device.raw.cmd_copy_image(
                commands,
                original.image,
                GENERAL,
                sheet.image.raw,
                GENERAL,
                &copies,
            );
        }
        Ok(())
    }

    pub(super) fn arrive(&self, number: u64) {
        let mut state = self.state.lock();
        state.arrived = state.arrived.max(number);
        self.changed.notify_all();
    }

    pub(super) fn wait_for(&self, number: u64) {
        let state = self.state.lock();
        drop(
            self.changed
                .wait_while(state, |state| state.arrived < number),
        );
    }

    pub(super) fn contents(&self) -> Option<Contents> {
        self.state.lock().sheet.as_ref().map(|sheet| Contents {
            image: sheet.image.raw,
            format: sheet.format,
            extent: [sheet.extent.width, sheet.extent.height],
        })
    }

    pub(super) fn read_in(&self, timeline: &Arc<Timeline>, count: u64) {
        self.state.lock().read.note(timeline, count);
    }

    pub(super) fn written_in(&self, timeline: &Arc<Timeline>, count: u64) {
        self.state.lock().written.note(timeline, count);
    }

    pub(super) fn clear(&self, device: &Device) {
        self.state.lock().drop_sheet(device);
    }
}
