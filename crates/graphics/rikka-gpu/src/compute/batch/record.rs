use rikka_vulkan::vk;
use rustc_hash::FxHashSet;

use crate::compute::context::Compute;
use crate::compute::timing::Clock;
use crate::core::device::RenderDevice;
use crate::error::Result;

use super::command::{Command, Key};
use super::dispatch::Launch;
use super::submit::BatchBarriers;

pub(super) fn record(
    compute: &Compute,
    cmd: vk::CommandBuffer,
    commands: &[Command],
    keys: &[Key],
    barriers: BatchBarriers<'_>,
    reads_back: bool,
    timed: Option<(&Clock, Vec<&'static str>)>,
) -> Result<()> {
    let shared = &compute.shared;
    let device = shared.device.handle();
    let begin =
        vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    unsafe { device.begin_command_buffer(cmd, &begin)? };
    let stamps = match timed {
        Some((clock, scopes)) => {
            let count = scopes.len() as u32;
            clock.prepare(cmd, scopes)?.map(|pool| (pool, count))
        }
        None => None,
    };
    open_batch(device, cmd, &barriers);

    shared.device.bind_heap(cmd);
    let mut recorder = CommandRecorder {
        device: &shared.device,
        cmd,
        bound: vk::Pipeline::null(),
        timestamps: stamps.map(|(pool, _)| pool),
    };
    let mut hazards = Hazards::default();
    for command in commands {
        let (reads, writes) = command.touches(keys);
        if hazards.conflicts(reads, writes) {
            full_barrier(device, cmd);
            hazards.clear();
        }
        hazards.note(reads, writes);
        recorder.record(command);
    }

    if let Some((pool, count)) = stamps {
        unsafe {
            device.cmd_write_timestamp2(cmd, vk::PipelineStageFlags2::ALL_COMMANDS, pool, count)
        };
    }
    close_batch(device, cmd, &barriers, reads_back);
    unsafe { device.end_command_buffer(cmd)? };
    Ok(())
}

fn open_batch(device: &rikka_vulkan::Device, cmd: vk::CommandBuffer, barriers: &BatchBarriers<'_>) {
    let ahead = [between_work()];
    let layouts: Vec<vk::ImageMemoryBarrier2<'_>> = barriers
        .fresh
        .iter()
        .map(|image| {
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_stage_mask(WORK_STAGES)
                .dst_access_mask(WORK_ACCESS)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image.handle())
                .subresource_range(image.range())
        })
        .chain(barriers.opening.iter().copied())
        .collect();
    let dependency = vk::DependencyInfo::default()
        .memory_barriers(&ahead)
        .image_memory_barriers(&layouts);
    unsafe { device.cmd_pipeline_barrier2(cmd, &dependency) };
}

fn close_batch(
    device: &rikka_vulkan::Device,
    cmd: vk::CommandBuffer,
    barriers: &BatchBarriers<'_>,
    reads_back: bool,
) {
    if !barriers.closing.is_empty() {
        let dependency = vk::DependencyInfo::default().image_memory_barriers(barriers.closing);
        unsafe { device.cmd_pipeline_barrier2(cmd, &dependency) };
    }
    if reads_back {
        let after = [vk::MemoryBarrier2::default()
            .src_stage_mask(WORK_STAGES)
            .src_access_mask(WRITES)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        let dependency = vk::DependencyInfo::default().memory_barriers(&after);
        unsafe { device.cmd_pipeline_barrier2(cmd, &dependency) };
    }
}

struct CommandRecorder<'a> {
    device: &'a RenderDevice,
    cmd: vk::CommandBuffer,
    bound: vk::Pipeline,
    timestamps: Option<vk::QueryPool>,
}

impl CommandRecorder<'_> {
    fn record(&mut self, command: &Command) {
        let (device, cmd) = (self.device, self.cmd);
        match command {
            Command::Dispatch {
                pipeline,
                launch,
                push,
                ..
            } => self.dispatch(*pipeline, *launch, push.bytes()),
            Command::Upload { image, rows, .. } => {
                device.copy_rows_to_image(cmd, *image, std::slice::from_ref(rows));
            }
            Command::Copy {
                from, to, region, ..
            } => {
                let info = vk::CopyImageInfo2::default()
                    .src_image(*from)
                    .src_image_layout(vk::ImageLayout::GENERAL)
                    .dst_image(*to)
                    .dst_image_layout(vk::ImageLayout::GENERAL)
                    .regions(std::slice::from_ref(region));
                unsafe { device.handle().cmd_copy_image2(cmd, &info) };
            }
            Command::Clear {
                image,
                range,
                color,
                ..
            } => unsafe {
                device.handle().cmd_clear_color_image(
                    cmd,
                    *image,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue { float32: *color },
                    std::slice::from_ref(range),
                );
            },
            Command::Fill { memory, value, .. } => device.fill_memory(cmd, memory, *value),
            Command::WriteBuffer { copy, .. }
            | Command::BufferOut { copy, .. }
            | Command::CopyBuffer { copy, .. } => {
                device.copy_memory(cmd, std::slice::from_ref(copy));
            }
            Command::ImageOut { image, rows, .. } => {
                device.copy_image_to_rows(cmd, *image, std::slice::from_ref(rows));
            }
            Command::Stamp { index } => {
                if let Some(pool) = self.timestamps {
                    let stage = vk::PipelineStageFlags2::ALL_COMMANDS;
                    unsafe {
                        device
                            .handle()
                            .cmd_write_timestamp2(cmd, stage, pool, *index)
                    };
                }
            }
        }
    }

    fn dispatch(&mut self, pipeline: vk::Pipeline, launch: Launch, push: &[u8]) {
        let (device, cmd) = (self.device, self.cmd);
        if pipeline != self.bound {
            let point = vk::PipelineBindPoint::COMPUTE;
            unsafe { device.handle().cmd_bind_pipeline(cmd, point, pipeline) };
            self.bound = pipeline;
        }
        if !push.is_empty() {
            device.push(cmd, 0, push);
        }
        match launch {
            Launch::Direct([x, y, z]) => unsafe { device.handle().cmd_dispatch(cmd, x, y, z) },
            Launch::Indirect(counts) => device.dispatch_indirect(cmd, counts),
        }
    }
}

pub(super) const WORK_STAGES: vk::PipelineStageFlags2 = vk::PipelineStageFlags2::COMPUTE_SHADER
    .union(vk::PipelineStageFlags2::ALL_TRANSFER)
    .union(vk::PipelineStageFlags2::DRAW_INDIRECT);

const WRITES: vk::AccessFlags2 =
    vk::AccessFlags2::SHADER_STORAGE_WRITE.union(vk::AccessFlags2::TRANSFER_WRITE);

const WORK_ACCESS: vk::AccessFlags2 = WRITES
    .union(vk::AccessFlags2::SHADER_SAMPLED_READ)
    .union(vk::AccessFlags2::SHADER_STORAGE_READ)
    .union(vk::AccessFlags2::TRANSFER_READ)
    .union(vk::AccessFlags2::INDIRECT_COMMAND_READ);

fn between_work() -> vk::MemoryBarrier2<'static> {
    vk::MemoryBarrier2::default()
        .src_stage_mask(WORK_STAGES)
        .src_access_mask(WRITES)
        .dst_stage_mask(WORK_STAGES)
        .dst_access_mask(WORK_ACCESS)
}

fn full_barrier(device: &rikka_vulkan::Device, cmd: vk::CommandBuffer) {
    let barrier = [between_work()];
    let dependency = vk::DependencyInfo::default().memory_barriers(&barrier);
    unsafe { device.cmd_pipeline_barrier2(cmd, &dependency) };
}

#[derive(Default)]
struct Hazards {
    written: FxHashSet<Key>,
    read: FxHashSet<Key>,
}

impl Hazards {
    fn conflicts(&self, reads: &[Key], writes: &[Key]) -> bool {
        reads.iter().any(|key| self.written.contains(key))
            || writes
                .iter()
                .any(|key| self.written.contains(key) || self.read.contains(key))
    }

    fn note(&mut self, reads: &[Key], writes: &[Key]) {
        self.read.extend(reads.iter().copied());
        self.written.extend(writes.iter().copied());
    }

    fn clear(&mut self) {
        self.written.clear();
        self.read.clear();
    }
}
