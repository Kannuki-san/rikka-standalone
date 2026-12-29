use std::any::Any;
use std::os::fd::BorrowedFd;
use std::sync::Arc;

use rikka_vulkan::vk;

use crate::core::copies::image_rows;
use crate::core::device::{QueueRole, RenderDevice};
use crate::core::frame::FrameTimeline;
use crate::core::image::{
    ImageAccess, QueueTransfer, color_subresource_layers, color_subresource_range, image_barrier,
    record_barriers,
};
use crate::core::recorder::Recorder;
use crate::drm::SharedMemory;
use crate::error::{Error, Result};
use crate::gpu::Gpu;
use crate::texture::packed::texel_bytes;
use crate::video::frame::{ExternalVideoFrame, VideoFrameImage, VideoPlane};
use crate::video::lease::FrameClaim;

const COPIED: ImageAccess = ImageAccess {
    stage: vk::PipelineStageFlags2::COPY,
    access: vk::AccessFlags2::TRANSFER_READ,
    layout: vk::ImageLayout::GENERAL,
};

const GIVEN_BACK: ImageAccess = ImageAccess {
    stage: vk::PipelineStageFlags2::ALL_COMMANDS,
    access: vk::AccessFlags2::NONE,
    layout: vk::ImageLayout::GENERAL,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoredPlane {
    pub offset: u32,
    pub stride: u32,
}

/// Copies decoded video into memory that other programs see.
pub struct VideoStore {
    device: Arc<RenderDevice>,
    timeline: Arc<FrameTimeline>,
    recorder: Option<Recorder>,
    next: u64,
}

#[must_use]
pub struct Storing {
    timeline: Arc<FrameTimeline>,
    value: u64,
    _frame: Box<dyn Any + Send>,
    _memory: Arc<SharedMemory>,
}

fn copy_of(
    plane: &VideoPlane,
    index: usize,
    into: StoredPlane,
    [width, height]: [u32; 2],
    memory: &SharedMemory,
) -> Result<vk::DeviceMemoryImageCopyKHR<'static>> {
    let texel_len = texel_bytes(plane.view_format)
        .filter(|texel| into.stride.is_multiple_of(*texel))
        .ok_or_else(|| {
            Error::Unsupported(format!(
                "cannot store video planes of {:?}",
                plane.view_format
            ))
        })?;
    let shift = u32::from(index > 0);
    let [width, height] = [width, height].map(|side| side.div_ceil(1 << shift));
    let end = u64::from(into.offset) + u64::from(into.stride) * u64::from(height);
    let memory = memory.whole();
    if end > memory.size || width * texel_len > into.stride {
        return Err(Error::Invalid(format!(
            "video plane of {width}x{height} does not fit into its memory"
        )));
    }
    let rows = vk::DeviceAddressRangeKHR {
        address: memory.address + u64::from(into.offset),
        size: end - u64::from(into.offset),
    };
    Ok(image_rows(rows, [0, 0], [width, height])
        .address_row_length(into.stride / texel_len)
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: plane.aspect,
            ..color_subresource_layers()
        }))
}

fn taken(image: &VideoFrameImage, family: u32) -> vk::ImageMemoryBarrier2<'static> {
    let queues = match image.source_queue_family {
        Some(source) => QueueTransfer {
            src: source,
            dst: family,
        },
        None => QueueTransfer::NONE,
    };
    let before = ImageAccess {
        stage: vk::PipelineStageFlags2::COPY,
        access: vk::AccessFlags2::NONE,
        layout: image.layout,
    };
    image_barrier(
        image.image,
        before,
        COPIED,
        queues,
        color_subresource_range(),
    )
}

fn given_back(image: &VideoFrameImage) -> vk::ImageMemoryBarrier2<'static> {
    image_barrier(
        image.image,
        COPIED,
        GIVEN_BACK,
        QueueTransfer::NONE,
        color_subresource_range(),
    )
}

impl VideoStore {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let device = Arc::clone(gpu.device());
        Ok(Self {
            timeline: FrameTimeline::named(Arc::clone(&device), "rikka.video.stores")?,
            recorder: Some(Recorder::new(&device, device.queue_family())?),
            device,
            next: 1,
        })
    }

    pub fn import(&self, file: BorrowedFd<'_>) -> Result<Arc<SharedMemory>> {
        SharedMemory::import(&self.device, file).map(Arc::new)
    }

    /// Stores 4:2:0 video whose chroma is packed, of a size in pixels.
    pub fn store(
        &mut self,
        mut frame: ExternalVideoFrame,
        into: &Arc<SharedMemory>,
        planes: [StoredPlane; 2],
        size: [u32; 2],
    ) -> Result<Storing> {
        if frame.planes.len() != planes.len() {
            return Err(Error::Unsupported("video is not of two planes".into()));
        }
        let copies = frame
            .planes
            .iter()
            .zip(planes)
            .enumerate()
            .map(|(index, (plane, place))| {
                Ok((plane.image, copy_of(plane, index, place, size, into)?))
            })
            .collect::<Result<Vec<_>>>()?;
        let finished = self.timeline.finished()?;
        let recorder = self
            .recorder
            .as_mut()
            .expect("a store records until it drops");
        let commands = recorder.command_buffer(&self.device, finished)?;
        let recorded = record(&self.device, commands, frame.lease.claim(), &copies);
        let value = self.next;
        let submitted = recorded.and_then(|()| {
            submit(
                &self.device,
                commands,
                frame.lease.claim(),
                (self.timeline.handle(), value),
            )
        });
        if let Err(error) = submitted {
            recorder.recycle(commands);
            return Err(error);
        }
        recorder.submitted(value, commands);
        self.next += 1;
        Ok(Storing {
            timeline: Arc::clone(&self.timeline),
            value,
            _frame: frame.lease.settle(),
            _memory: Arc::clone(into),
        })
    }
}

fn record(
    device: &RenderDevice,
    commands: vk::CommandBuffer,
    claim: &FrameClaim,
    copies: &[(vk::Image, vk::DeviceMemoryImageCopyKHR<'_>)],
) -> Result<()> {
    let handle = device.handle();
    let family = device.queue_family();
    let begin =
        vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    unsafe { handle.begin_command_buffer(commands, &begin) }?;
    let images = claim.images.iter();
    let before: Vec<_> = images.map(|image| taken(image, family)).collect();
    record_barriers(device, commands, &before);
    for (image, copy) in copies {
        device.copy_image_to_rows(commands, *image, std::slice::from_ref(copy));
    }
    let after: Vec<_> = claim.images.iter().map(given_back).collect();
    record_barriers(device, commands, &after);
    Ok(unsafe { handle.end_command_buffer(commands) }?)
}

fn submit(
    device: &RenderDevice,
    commands: vk::CommandBuffer,
    claim: &FrameClaim,
    done: (vk::Semaphore, u64),
) -> Result<()> {
    let named = |(semaphore, value): &(vk::Semaphore, u64), stage| {
        vk::SemaphoreSubmitInfo::default()
            .semaphore(*semaphore)
            .value(*value)
            .stage_mask(stage)
    };
    let waits = claim.waits.iter();
    let waits: Vec<_> = waits
        .map(|wait| named(wait, vk::PipelineStageFlags2::COPY))
        .collect();
    let signals = claim.signals.iter().chain([&done]);
    let signals: Vec<_> = signals
        .map(|signal| named(signal, vk::PipelineStageFlags2::ALL_COMMANDS))
        .collect();
    let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
    let batch = vk::SubmitInfo2::default()
        .wait_semaphore_infos(&waits)
        .command_buffer_infos(&buffers)
        .signal_semaphore_infos(&signals);
    device.submit(QueueRole::Graphics, &[batch], vk::Fence::null())
}

impl Storing {
    /// Whether the video lies in its memory.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.timeline.reached(self.value)
    }

    /// Waits until the video lies in its memory.
    pub fn wait(&self) -> Result<()> {
        self.timeline.wait(self.value)
    }
}

impl Drop for Storing {
    fn drop(&mut self) {
        if let Err(error) = self.wait() {
            tracing::warn!("failed to wait for stored video: {error}");
        }
    }
}

impl Drop for VideoStore {
    fn drop(&mut self) {
        if let Err(error) = self.timeline.wait(self.next - 1) {
            tracing::warn!("failed to wait for stored video: {error}");
            self.device.wait_idle();
        }
        if let Some(recorder) = self.recorder.take() {
            recorder.destroy(&self.device);
        }
    }
}

impl std::fmt::Debug for VideoStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoStore")
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Storing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Storing")
            .field("value", &self.value)
            .finish_non_exhaustive()
    }
}
