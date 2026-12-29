use std::any::Any;
use std::os::fd::BorrowedFd;
use std::sync::Arc;

use ash::vk;

use crate::core::device::{QueueRole, RenderDevice};
use crate::core::frame::FrameTimeline;
use crate::core::image::{
    ImageAccess, QueueTransfer, color_subresource_range, image_barrier, record_barriers,
};
use crate::core::recorder::Recorder;
use crate::drm::{buffer_len, import_memory};
use crate::error::{Error, Result};
use crate::gpu::Gpu;
use crate::video::frame::{ExternalVideoFrame, VideoFrameImage, VideoPlane};
use crate::video::lease::FrameClaim;

const COPIED: ImageAccess = ImageAccess {
    stage: vk::PipelineStageFlags2::COPY,
    access: vk::AccessFlags2::TRANSFER_READ,
    layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
};

const GIVEN_BACK: ImageAccess = ImageAccess {
    stage: vk::PipelineStageFlags2::ALL_COMMANDS,
    access: vk::AccessFlags2::NONE,
    layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
};

pub struct SharedMemory {
    device: Arc<RenderDevice>,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    len: u64,
}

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

impl SharedMemory {
    fn import(device: &Arc<RenderDevice>, file: BorrowedFd<'_>) -> Result<Self> {
        let len = buffer_len(file)?;
        let mut external = vk::ExternalMemoryBufferCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let info = vk::BufferCreateInfo::default()
            .size(len)
            .usage(vk::BufferUsageFlags::TRANSFER_DST)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut external);
        let handle = device.handle();
        let buffer = unsafe { handle.create_buffer(&info, None) }?;
        let requirements = unsafe { handle.get_buffer_memory_requirements(buffer) };
        let bound = import_memory(device, file, requirements, None).and_then(|memory| {
            match unsafe { handle.bind_buffer_memory(buffer, memory, 0) } {
                Ok(()) => Ok(memory),
                Err(error) => {
                    unsafe { handle.free_memory(memory, None) };
                    Err(error.into())
                }
            }
        });
        match bound {
            Ok(memory) => Ok(Self {
                device: Arc::clone(device),
                buffer,
                memory,
                len,
            }),
            Err(error) => {
                unsafe { handle.destroy_buffer(buffer, None) };
                Err(error)
            }
        }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        unsafe {
            self.device.handle().destroy_buffer(self.buffer, None);
            self.device.handle().free_memory(self.memory, None);
        }
    }
}

fn texel_len(format: vk::Format) -> Option<u32> {
    match format {
        vk::Format::R8_UNORM => Some(1),
        vk::Format::R8G8_UNORM | vk::Format::R16_UNORM => Some(2),
        vk::Format::R16G16_UNORM => Some(4),
        _ => None,
    }
}

fn copy_of(
    plane: &VideoPlane,
    index: usize,
    into: StoredPlane,
    [width, height]: [u32; 2],
    len: u64,
) -> Result<vk::BufferImageCopy2<'static>> {
    let texel_len = texel_len(plane.view_format)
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
    if end > len || width * texel_len > into.stride {
        return Err(Error::Invalid(format!(
            "video plane of {width}x{height} does not fit into its memory"
        )));
    }
    Ok(vk::BufferImageCopy2::default()
        .buffer_offset(into.offset.into())
        .buffer_row_length(into.stride / texel_len)
        .image_subresource(
            vk::ImageSubresourceLayers::default()
                .aspect_mask(plane.aspect)
                .layer_count(1),
        )
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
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
                Ok((plane.image, copy_of(plane, index, place, size, into.len)?))
            })
            .collect::<Result<Vec<_>>>()?;
        let finished = self.timeline.finished()?;
        let recorder = self
            .recorder
            .as_mut()
            .expect("a store records until it drops");
        let commands = recorder.command_buffer(&self.device, finished)?;
        let recorded = record(
            &self.device,
            commands,
            frame.lease.claim(),
            &copies,
            into.buffer,
        );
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
    copies: &[(vk::Image, vk::BufferImageCopy2<'_>)],
    into: vk::Buffer,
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
        let copy = vk::CopyImageToBufferInfo2::default()
            .src_image(*image)
            .src_image_layout(COPIED.layout)
            .dst_buffer(into)
            .regions(std::slice::from_ref(copy));
        unsafe { handle.cmd_copy_image_to_buffer2(commands, &copy) };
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

impl std::fmt::Debug for SharedMemory {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedMemory")
            .field("len", &self.len)
            .finish_non_exhaustive()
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
