mod images;
mod pipelines;
mod plan;
mod raw;

use std::collections::VecDeque;
use std::sync::Arc;

use ash::vk;
use gpu_allocator::MemoryLocation;

use self::images::{Sheet, Sheets};
use self::pipelines::{MOST_IMAGES, Pipelines, SAMPLERS, STAGES};
use self::plan::{Plan, Step, Target};
use self::raw::Push;
use super::picture::Shape;
use crate::gpu::{Buffer, Device, Error, Timeline};
use crate::swapchain::{self, Borrowed, COLOR, Destination, Frame, GENERAL, borrowing};

struct Flight {
    pool: vk::CommandPool,
    commands: vk::CommandBuffer,
    descriptors: (vk::DescriptorPool, u32),
    memory: Option<Buffer>,
    done: u64,
}

pub(super) struct Painter {
    device: &'static Device,
    timeline: Arc<Timeline>,
    pipelines: Pipelines,
    flights: VecDeque<Flight>,
    sheets: Sheets,
}

#[derive(Clone, Copy)]
struct Canvas {
    image: vk::Image,
    view: vk::ImageView,
}

struct Used {
    sheets: Vec<Sheet>,
    borrowed: Vec<Borrowed>,
}

impl Painter {
    pub(super) fn new(device: &'static Device) -> Result<Self, Error> {
        Ok(Self {
            device,
            timeline: Arc::new(Timeline::new(device)?),
            pipelines: Pipelines::new(device)?,
            flights: VecDeque::new(),
            sheets: Sheets::default(),
        })
    }

    fn flight(&mut self) -> Result<Flight, Error> {
        const MOST_FLIGHTS: usize = 4;
        let raw = &self.device.raw;
        let is_free = self.flights.front().is_some_and(|flight| {
            self.timeline.is_finished(flight.done) || self.flights.len() >= MOST_FLIGHTS
        });
        if is_free && let Some(flight) = self.flights.pop_front() {
            self.timeline.wait(flight.done);
            unsafe {
                raw.reset_command_pool(flight.pool, vk::CommandPoolResetFlags::empty())?;
            }
            return Ok(flight);
        }
        let information = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::TRANSIENT)
            .queue_family_index(self.device.family);
        let pool = unsafe { raw.create_command_pool(&information, None)? };
        let information = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .command_buffer_count(1);
        Ok(Flight {
            pool,
            commands: unsafe { raw.allocate_command_buffers(&information)? }[0],
            descriptors: (vk::DescriptorPool::null(), 0),
            memory: None,
            done: 0,
        })
    }

    pub(super) fn paint(
        &mut self,
        to: Destination,
        [width, height]: [u32; 2],
        corner: [i32; 2],
        shapes: &[Shape],
    ) -> Result<Frame, Error> {
        let extent = vk::Extent2D { width, height };
        let pending = swapchain::begin(self.device, to, extent)?;
        let borrowing = borrowing();
        let mut flight = self.flight()?;
        let mut plan = Plan::new(self.device, &self.timeline, &mut self.sheets);
        let whole = Canvas {
            image: pending.image,
            view: pending.view,
        };
        let planned = plan.whole(shapes, [width, height], corner.map(|side| side as f32));
        let recorded =
            planned.and_then(|()| record(self.device, &self.pipelines, &mut flight, whole, &plan));
        let used = Used {
            sheets: plan.sheets,
            borrowed: plan.borrowed,
        };
        let drawn = recorded.and_then(|()| {
            let signals = [vk::SemaphoreSubmitInfo::default()
                .semaphore(pending.finished)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
            self.timeline.submit(flight.commands, &[], &signals)
        });
        let count = drawn.as_ref().copied().unwrap_or_default();
        flight.done = count;
        self.flights.push_back(flight);
        self.sheets
            .give_back(self.device, &self.timeline, used.sheets, count);
        if let Err(error) = drawn {
            swapchain::give_back(&used.borrowed);
            return Err(error);
        }
        for shape in shapes {
            shape.surfaces(&mut |surface| surface.canvas.read_in(&self.timeline, count));
        }
        let frame = swapchain::finish(self.device, to, &pending, &used.borrowed);
        drop(borrowing);
        frame
    }
}

fn bytes_of<T: Copy>(all: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(all.as_ptr().cast(), size_of_val(all)) }
}

fn record(
    device: &Device,
    pipelines: &Pipelines,
    flight: &mut Flight,
    whole: Canvas,
    plan: &Plan<'_>,
) -> Result<(), Error> {
    const ALIGNMENT: usize = 16;
    let raw = &device.raw;
    let commands = flight.commands;
    let parts = [
        bytes_of(&plan.quads),
        bytes_of(&plan.clips),
        bytes_of(&plan.stops),
        bytes_of(&plan.filters),
        &plan.bytes,
    ];
    let mut len = 0;
    let starts = parts.map(|part| {
        let start = len;
        len = (len + part.len()).next_multiple_of(ALIGNMENT);
        start
    });
    let memory = room(device, flight, len as u64)?;
    let (Some(mapped), address, buffer) = (memory.mapped, memory.address, memory.raw) else {
        return Err(Error::NoGpu);
    };
    for (part, start) in parts.iter().zip(starts) {
        unsafe {
            (mapped as *mut u8)
                .add(start)
                .copy_from_nonoverlapping(part.as_ptr(), part.len());
        }
    }
    let views = &plan.views[..plan.views.len().min(MOST_IMAGES as usize)];
    let set = set(device, pipelines, flight, views)?;
    let recording = Recording {
        device,
        pipelines,
        commands,
        whole,
        sheets: &plan.sheets,
        buffer,
        bytes_start: starts[4],
        push: Push {
            quads: address + starts[0] as u64,
            clips: address + starts[1] as u64,
            stops: address + starts[2] as u64,
            filters: address + starts[3] as u64,
            extent: [0.0; 2],
        },
    };
    let information =
        vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    unsafe {
        raw.begin_command_buffer(commands, &information)?;
        recording.take();
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        raw.cmd_bind_descriptor_sets(commands, graphics, pipelines.layout, 0, &[set], &[]);
        for step in &plan.steps {
            recording.step(step);
        }
        recording.give();
        raw.end_command_buffer(commands)?;
    }
    Ok(())
}

struct Recording<'plan> {
    device: &'plan Device,
    pipelines: &'plan Pipelines,
    commands: vk::CommandBuffer,
    whole: Canvas,
    sheets: &'plan [Sheet],
    buffer: vk::Buffer,
    bytes_start: usize,
    push: Push,
}

impl Recording<'_> {
    fn canvas(&self, target: Target) -> Canvas {
        match target {
            Target::Whole => self.whole,
            Target::Sheet(index) => Canvas {
                image: self.sheets[index].image.raw,
                view: self.sheets[index].view,
            },
        }
    }

    fn take(&self) {
        let everything = vk::PipelineStageFlags2::ALL_COMMANDS;
        let written = vk::AccessFlags2::MEMORY_WRITE;
        let memory = [vk::MemoryBarrier2::default()
            .src_stage_mask(everything)
            .src_access_mask(written)
            .dst_stage_mask(everything)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | written)];
        let whole = std::iter::once(self.whole.image);
        let images: Vec<_> = whole
            .chain(self.sheets.iter().map(|sheet| sheet.image.raw))
            .map(|image| {
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(everything)
                    .dst_stage_mask(everything)
                    .dst_access_mask(vk::AccessFlags2::MEMORY_READ | written)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(GENERAL)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(image)
                    .subresource_range(COLOR)
            })
            .collect();
        let dependency = vk::DependencyInfo::default()
            .memory_barriers(&memory)
            .image_memory_barriers(&images);
        unsafe {
            self.device
                .raw
                .cmd_pipeline_barrier2(self.commands, &dependency)
        };
    }

    fn settle(&self) {
        let written = vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
            | vk::PipelineStageFlags2::ALL_TRANSFER;
        let read = vk::PipelineStageFlags2::FRAGMENT_SHADER;
        let barriers = [vk::MemoryBarrier2::default()
            .src_stage_mask(written)
            .src_access_mask(
                vk::AccessFlags2::COLOR_ATTACHMENT_WRITE | vk::AccessFlags2::TRANSFER_WRITE,
            )
            .dst_stage_mask(written | read)
            .dst_access_mask(
                vk::AccessFlags2::SHADER_SAMPLED_READ
                    | vk::AccessFlags2::COLOR_ATTACHMENT_READ
                    | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                    | vk::AccessFlags2::TRANSFER_READ
                    | vk::AccessFlags2::TRANSFER_WRITE,
            )];
        let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
        unsafe {
            self.device
                .raw
                .cmd_pipeline_barrier2(self.commands, &dependency)
        };
    }

    fn give(&self) {
        let images = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .old_layout(GENERAL)
            .new_layout(GENERAL)
            .src_queue_family_index(self.device.family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .image(self.whole.image)
            .subresource_range(COLOR)];
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&images);
        unsafe {
            self.device
                .raw
                .cmd_pipeline_barrier2(self.commands, &dependency)
        };
    }

    fn step(&self, step: &Step) {
        match step {
            Step::Draw {
                to,
                extent,
                is_fresh,
                runs,
            } => {
                self.begin(*to, *extent, *is_fresh);
                for (blend, quads) in runs {
                    self.draw(self.pipelines.blending(*blend), quads.start, quads.end);
                }
                unsafe { self.device.raw.cmd_end_rendering(self.commands) };
            }
            Step::Filter { to, extent, number } => {
                self.begin(*to, *extent, true);
                self.draw(self.pipelines.filter, *number, number + 1);
                unsafe { self.device.raw.cmd_end_rendering(self.commands) };
            }
            Step::Fill { to, extent, start } => self.fill(*to, *extent, *start),
            Step::Copy {
                from,
                corner,
                to,
                extent,
            } => self.copy(*from, *corner, *to, *extent),
        }
        self.settle();
    }

    fn draw(&self, pipeline: vk::Pipeline, first: u32, end: u32) {
        const CORNERS: u32 = 4;
        let raw = &self.device.raw;
        unsafe {
            raw.cmd_bind_pipeline(self.commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
            raw.cmd_draw(self.commands, CORNERS, end - first, 0, first);
        }
    }

    fn begin(&self, to: Target, [width, height]: [u32; 2], is_fresh: bool) {
        let raw = &self.device.raw;
        let attachments = [vk::RenderingAttachmentInfo::default()
            .image_view(self.canvas(to).view)
            .image_layout(GENERAL)
            .load_op(if is_fresh {
                vk::AttachmentLoadOp::CLEAR
            } else {
                vk::AttachmentLoadOp::LOAD
            })
            .store_op(vk::AttachmentStoreOp::STORE)];
        let area = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: vk::Extent2D { width, height },
        };
        let rendering = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&attachments);
        let extent = [width as f32, height as f32];
        let viewport = vk::Viewport {
            width: extent[0],
            height: extent[1],
            max_depth: 1.0,
            ..vk::Viewport::default()
        };
        let push = [Push {
            extent,
            ..self.push
        }];
        unsafe {
            raw.cmd_begin_rendering(self.commands, &rendering);
            raw.cmd_set_viewport(self.commands, 0, &[viewport]);
            raw.cmd_set_scissor(self.commands, 0, &[area]);
            let layout = self.pipelines.layout;
            raw.cmd_push_constants(self.commands, layout, STAGES, 0, bytes_of(&push));
        }
    }

    fn fill(&self, to: Target, [width, height]: [u32; 2], start: usize) {
        let copies = [vk::BufferImageCopy {
            buffer_offset: (self.bytes_start + start) as u64,
            image_subresource: LAYERS,
            image_extent: vk::Extent3D {
                width,
                height,
                depth: 1,
            },
            ..vk::BufferImageCopy::default()
        }];
        let image = self.canvas(to).image;
        unsafe {
            self.device.raw.cmd_copy_buffer_to_image(
                self.commands,
                self.buffer,
                image,
                GENERAL,
                &copies,
            );
        }
    }

    fn copy(&self, from: Target, [x, y]: [i32; 2], to: Target, [width, height]: [u32; 2]) {
        let copies = [vk::ImageCopy {
            src_subresource: LAYERS,
            src_offset: vk::Offset3D { x, y, z: 0 },
            dst_subresource: LAYERS,
            dst_offset: vk::Offset3D::default(),
            extent: vk::Extent3D {
                width,
                height,
                depth: 1,
            },
        }];
        unsafe {
            self.device.raw.cmd_copy_image(
                self.commands,
                self.canvas(from).image,
                GENERAL,
                self.canvas(to).image,
                GENERAL,
                &copies,
            );
        }
    }
}

const LAYERS: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

fn room<'flight>(
    device: &Device,
    flight: &'flight mut Flight,
    len: u64,
) -> Result<&'flight Buffer, Error> {
    const LEAST: u64 = 16 << 10;
    if let Some(small) = flight.memory.take_if(|memory| memory.len < len) {
        small.destroy(device);
    }
    match &mut flight.memory {
        Some(memory) => Ok(memory),
        none => Ok(none.insert(Buffer::new(
            device,
            len.next_power_of_two().max(LEAST),
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryLocation::CpuToGpu,
        )?)),
    }
}

fn set(
    device: &Device,
    pipelines: &Pipelines,
    flight: &mut Flight,
    views: &[vk::ImageView],
) -> Result<vk::DescriptorSet, Error> {
    const LEAST: u32 = 64;
    let raw = &device.raw;
    let wanted = views.len() as u32;
    let (pool, capacity) = flight.descriptors;
    if capacity < wanted || pool == vk::DescriptorPool::null() {
        let capacity = wanted.next_power_of_two().max(LEAST);
        let sizes = [
            (vk::DescriptorType::SAMPLER, SAMPLERS),
            (vk::DescriptorType::SAMPLED_IMAGE, capacity),
        ]
        .map(|(kind, count)| {
            vk::DescriptorPoolSize::default()
                .ty(kind)
                .descriptor_count(count)
        });
        let information = vk::DescriptorPoolCreateInfo::default()
            .max_sets(1)
            .pool_sizes(&sizes);
        unsafe {
            raw.destroy_descriptor_pool(pool, None);
            let pool = raw.create_descriptor_pool(&information, None)?;
            flight.descriptors = (pool, capacity);
        }
    } else {
        unsafe {
            raw.reset_descriptor_pool(pool, vk::DescriptorPoolResetFlags::empty())?;
        }
    }
    let counts = [wanted];
    let mut counts =
        vk::DescriptorSetVariableDescriptorCountAllocateInfo::default().descriptor_counts(&counts);
    let layouts = [pipelines.set_layout];
    let information = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(flight.descriptors.0)
        .set_layouts(&layouts)
        .push_next(&mut counts);
    let set = unsafe { raw.allocate_descriptor_sets(&information)? }[0];
    let images: Vec<_> = views
        .iter()
        .map(|view| {
            vk::DescriptorImageInfo::default()
                .image_view(*view)
                .image_layout(GENERAL)
        })
        .collect();
    if !images.is_empty() {
        let writes = [vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&images)];
        unsafe { raw.update_descriptor_sets(&writes, &[]) };
    }
    Ok(set)
}
