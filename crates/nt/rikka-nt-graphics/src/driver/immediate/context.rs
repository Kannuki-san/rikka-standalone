use std::collections::VecDeque;
use std::sync::Arc;

use ash::vk;
use smallvec::SmallVec;

use super::bound::{Bound, Dirty, GRAPHICS_STAGES, STAGES, STREAMS};
use super::counting::Counters;
use super::following::in_order;
use super::hazards::{Phase, Use};
use super::joined::Pipelines;
use super::program::Made;
use super::query::Query;
use super::resource::Resource;
use super::shader::Shader;
use super::storage::{Releases, Storage};
use super::view::{ShaderView, TargetView};
use crate::driver::cubin::Launches;
use crate::fences::Fence;
use crate::gpu::{Device, Draft, Error, Format, Ring, Timeline, blank_image, first_layout};
use crate::video::Side;
use rikka_nt_hazards::{Hazards, Phases};

const DESCRIPTOR_BLOCK: u64 = 4 << 20;
const SCRATCH_BLOCK: u64 = 1 << 20;
const CONSTANT_BLOCK: u64 = 4 << 20;
const DRAWS_TO_BEGIN_WITH: u32 = 512;

#[derive(Debug)]
pub(in crate::driver) enum Garbage {
    Resource(Box<Resource>),
    Picture(Box<Side>),
    Storage(Box<Storage>),
    ShaderView(Box<ShaderView>),
    TargetView(Box<TargetView>),
    Shader(Box<Shader>),
    Query(Box<Query>),
    Pipeline(vk::Pipeline),
    View(vk::ImageView),
    Launches(Box<Launches>),
}

#[derive(Clone, Copy, Debug)]
struct Recording {
    pool: vk::CommandPool,
    commands: vk::CommandBuffer,
}

#[derive(Clone, Copy)]
pub(in crate::driver) struct Clear {
    pub(in crate::driver) target: &'static TargetView,
    pub(in crate::driver) value: vk::ClearValue,
    pub(in crate::driver) aspects: vk::ImageAspectFlags,
}

pub(in crate::driver) struct Context {
    pub(in crate::driver) device: &'static Device,
    pub(in crate::driver) timeline: Arc<Timeline>,
    recording: Option<Recording>,
    waiting: VecDeque<(u64, Recording)>,
    garbage: VecDeque<(u64, Garbage)>,
    pub(in crate::driver) descriptors: Ring,
    pub(in crate::driver) constants: Ring,
    pub(super) scratch: Ring,
    pub(super) drafts: [Draft; STAGES.len()],
    pub(super) made: [Option<&'static Made>; GRAPHICS_STAGES],
    pub(super) writing: Dirty,
    pub(in crate::driver) draw_count: u32,
    pub(in crate::driver) counters: Counters,
    pub(in crate::driver) wants_counters: bool,
    pub(in crate::driver) pipelines: Pipelines,
    pub(in crate::driver) done: u64,
    releases: Arc<Releases>,
    hazards: Hazards,
    pub(super) uses: Vec<Use<'static>>,
    pub(in crate::driver) is_drawing: bool,
    pub(in crate::driver) is_capturing: bool,
    pub(in crate::driver) captured: [vk::Buffer; STREAMS],
    pub(in crate::driver) captured_count: u32,
    pub(in crate::driver) clears: Vec<Clear>,
    pub(in crate::driver) bound: Bound,
    pub(in crate::driver) dirty: Dirty,
    fresh: Vec<(vk::Image, vk::ImageSubresourceRange, Option<Format>)>,
    followed: Vec<&'static Resource>,
    since: u64,
    uploaded: u64,
    waits: Vec<vk::SemaphoreSubmitInfo<'static>>,
}

fn record_barrier(raw: &ash::Device, commands: vk::CommandBuffer, barrier: vk::MemoryBarrier2<'_>) {
    let barriers = [barrier];
    let dependency = vk::DependencyInfo::default().memory_barriers(&barriers);
    unsafe { raw.cmd_pipeline_barrier2(commands, &dependency) };
}

impl Context {
    pub(in crate::driver) fn new(device: &'static Device, releases: Arc<Releases>) -> Self {
        let descriptors = vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT
            | vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT;
        let timeline = releases.timeline().clone();
        Self {
            device,
            recording: None,
            waiting: VecDeque::new(),
            garbage: VecDeque::new(),
            descriptors: Ring::new(timeline.clone(), descriptors, DESCRIPTOR_BLOCK),
            constants: Ring::new(
                timeline.clone(),
                vk::BufferUsageFlags::UNIFORM_BUFFER,
                CONSTANT_BLOCK,
            ),
            scratch: Ring::new(
                timeline.clone(),
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
                SCRATCH_BLOCK,
            ),
            drafts: STAGES.map(|_| Draft::new(device.descriptors.set_len)),
            made: [None; GRAPHICS_STAGES],
            writing: Dirty::NONE,
            draw_count: 0,
            counters: Counters::new(timeline.clone()),
            wants_counters: false,
            pipelines: Pipelines::default(),
            done: 0,
            releases,
            hazards: Hazards::default(),
            uses: Vec::new(),
            is_drawing: false,
            is_capturing: false,
            captured: [vk::Buffer::null(); STREAMS],
            captured_count: 0,
            clears: Vec::new(),
            bound: Bound::default(),
            dirty: Dirty::ALL,
            fresh: Vec::new(),
            followed: Vec::new(),
            since: 0,
            uploaded: 0,
            waits: Vec::new(),
            timeline,
        }
    }

    pub(in crate::driver) fn submission(&self) -> u64 {
        self.timeline.next()
    }

    fn begin(&mut self) -> Result<vk::CommandBuffer, Error> {
        let raw = &self.device.raw;
        let is_free = self
            .waiting
            .front()
            .is_some_and(|(count, _)| self.timeline.is_finished(*count));
        let recording = if is_free && let Some((_, recording)) = self.waiting.pop_front() {
            unsafe {
                raw.reset_command_pool(recording.pool, vk::CommandPoolResetFlags::empty())?;
            }
            recording
        } else {
            let information = vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::TRANSIENT)
                .queue_family_index(self.device.family);
            let pool = unsafe { raw.create_command_pool(&information, None)? };
            let information = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .command_buffer_count(1);
            Recording {
                pool,
                commands: unsafe { raw.allocate_command_buffers(&information)? }[0],
            }
        };
        let information = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        unsafe { raw.begin_command_buffer(recording.commands, &information)? };
        self.recording = Some(recording);
        self.dirty = Dirty::ALL;
        Ok(recording.commands)
    }

    pub(in crate::driver) fn current(&self) -> Option<vk::CommandBuffer> {
        Some(self.recording?.commands)
    }

    pub(in crate::driver) fn commands(&mut self) -> Result<vk::CommandBuffer, Error> {
        let commands = match self.recording {
            Some(recording) => recording.commands,
            None => self.begin()?,
        };
        self.settle_fresh(commands);
        Ok(commands)
    }

    pub(in crate::driver) fn plain_commands(&mut self) -> Result<vk::CommandBuffer, Error> {
        self.flush_clears()?;
        self.end_drawing();
        self.commands()
    }

    pub(in crate::driver) fn welcome(&mut self, resource: &Resource, is_blank: bool) {
        if let (Some(image), Some(texture)) = (resource.image(), resource.texture()) {
            let format = is_blank.then_some(texture.format);
            self.fresh.push((image, texture.whole(), format));
            resource.use_in(self.submission());
        }
    }

    pub(in crate::driver) fn follow(&mut self, resource: &'static Resource) {
        if resource.following.is_some() {
            self.followed.push(resource);
        }
    }

    pub(in crate::driver) fn blank_buffer(
        &mut self,
        resource: &'static Resource,
    ) -> Result<(), Error> {
        const WORD_LEN: u64 = 4;
        let Some(place) = resource.buffer() else {
            return Ok(());
        };
        let len = resource.len / WORD_LEN * WORD_LEN;
        if len > 0 {
            let commands = self.transfer(&[(resource, true)])?;
            let raw = &self.device.raw;
            unsafe { raw.cmd_fill_buffer(commands, place.raw, place.offset, len, 0) };
        }
        Ok(())
    }

    pub(in crate::driver) fn admit_fresh(&mut self) -> Result<(), Error> {
        if !self.fresh.is_empty() {
            self.commands()?;
        }
        Ok(())
    }

    fn settle_fresh(&mut self, commands: vk::CommandBuffer) {
        if self.fresh.is_empty() {
            return;
        }
        self.end_drawing();
        let fresh = std::mem::take(&mut self.fresh);
        let raw = &self.device.raw;
        let layouts: Vec<_> = fresh
            .iter()
            .map(|(image, range, _)| first_layout(*image, *range))
            .collect();
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&layouts);
        unsafe { raw.cmd_pipeline_barrier2(commands, &dependency) };
        for (image, range, format) in &fresh {
            if let Some(format) = format {
                blank_image(raw, commands, *image, *range, *format);
            }
        }
        if fresh.iter().any(|(_, _, format)| format.is_some()) {
            record_barrier(raw, commands, self.hazards.show_everything());
        }
    }

    pub(in crate::driver) fn end_drawing(&mut self) {
        if !std::mem::take(&mut self.is_drawing) {
            return;
        }
        if let Some(recording) = self.recording {
            self.end_capture(recording.commands);
            self.close_counters(recording.commands, None);
            unsafe { self.device.raw.cmd_end_rendering(recording.commands) };
        }
        self.dirty |= Dirty::TARGETS;
    }

    pub(super) fn needed(&self, asked: &Use<'_>) -> Phases {
        asked.needed(&self.hazards)
    }

    pub(super) fn note(&mut self, done: &Use<'_>) {
        done.note(&mut self.hazards);
        done.resource.use_in(self.submission());
    }

    pub(super) fn show(&mut self, to: Phases) -> Result<(), Error> {
        if to.is_empty() {
            return Ok(());
        }
        self.end_drawing();
        let commands = self.commands()?;
        record_barrier(&self.device.raw, commands, self.hazards.show(to));
        Ok(())
    }

    pub(in crate::driver) fn show_everything(&mut self) -> Result<(), Error> {
        self.end_drawing();
        let commands = self.commands()?;
        record_barrier(&self.device.raw, commands, self.hazards.show_everything());
        Ok(())
    }

    pub(super) fn guard(&mut self, uses: &[Use<'_>]) -> Result<(), Error> {
        self.admit_fresh()?;
        let mut needed = Phases::default();
        for asked in uses {
            needed |= self.needed(asked);
        }
        self.show(needed)?;
        for done in uses {
            self.note(done);
        }
        Ok(())
    }

    pub(in crate::driver) fn use_alone(
        &mut self,
        uses: &[Use<'_>],
    ) -> Result<vk::CommandBuffer, Error> {
        self.flush_clears()?;
        self.end_drawing();
        self.guard(uses)?;
        self.commands()
    }

    pub(in crate::driver) fn transfer(
        &mut self,
        uses: &[(&Resource, bool)],
    ) -> Result<vk::CommandBuffer, Error> {
        let uses: SmallVec<[Use<'_>; 2]> = { uses.iter() }
            .map(|(resource, writes)| match writes {
                true => Use::writing(resource, Phase::Transfers),
                false => Use::reading(resource, Phase::Transfers),
            })
            .collect();
        self.use_alone(&uses)
    }

    pub(in crate::driver) fn note_upload(&mut self, len: u64) -> Result<(), Error> {
        const MOST_WAITING: u64 = 64 << 20;
        self.uploaded += len;
        if self.uploaded >= MOST_WAITING {
            self.submit(&[], &[])?;
        }
        Ok(())
    }

    pub(in crate::driver) fn keep_busy(&mut self) -> Result<(), Error> {
        if self.draw_count >= DRAWS_TO_BEGIN_WITH
            && self.timeline.is_finished(self.timeline.submitted())
        {
            self.submit(&[], &[])?;
        }
        Ok(())
    }

    pub(in crate::driver) fn submit(
        &mut self,
        waits: &[vk::SemaphoreSubmitInfo],
        signals: &[vk::SemaphoreSubmitInfo],
    ) -> Result<u64, Error> {
        self.flush_clears()?;
        self.end_drawing();
        self.admit_fresh()?;
        if !signals.is_empty() {
            self.commands()?;
        }
        let Some(recording) = self.recording.take() else {
            return Ok(self.timeline.submitted());
        };
        self.close_counters(recording.commands, None);
        unsafe { self.device.raw.end_command_buffer(recording.commands)? };
        crate::latency::submit();
        let earlier = std::mem::take(&mut self.waits);
        let used = self
            .followed
            .iter()
            .filter(|resource| resource.last_use() >= self.since)
            .filter_map(|resource| resource.following.as_ref());
        let count = in_order(used, |befores, afters| {
            let waits = [waits, &earlier, befores].concat();
            let signals = [signals, afters].concat();
            self.timeline.submit(recording.commands, &waits, &signals)
        })?;
        self.since = count + 1;
        self.waiting.push_back((count, recording));
        self.descriptors.submitted(count);
        self.constants.submitted(count);
        self.scratch.submitted(count);
        self.releases.submitted(count, self.done);
        self.draw_count = 0;
        self.uploaded = 0;
        self.collect();
        Ok(count)
    }

    pub(in crate::driver) fn submit_uses(&mut self, resource: &Resource) -> Result<u64, Error> {
        let used = resource.last_use();
        if used > self.timeline.submitted() {
            self.submit(&[], &[])?;
        }
        Ok(used)
    }

    pub(in crate::driver) fn settle(
        &mut self,
        resource: &Resource,
        waits: bool,
    ) -> Result<bool, Error> {
        let used = self.submit_uses(resource)?;
        if self.timeline.is_finished(used) {
            return Ok(true);
        }
        if waits {
            self.timeline.wait(used);
        }
        Ok(waits)
    }

    pub(in crate::driver) fn signal(
        &mut self,
        fence: &Arc<Fence>,
        value: u64,
    ) -> Result<(), Error> {
        let grows = fence.prepare(value)?;
        let commands = self.plain_commands()?;
        record_barrier(&self.device.raw, commands, self.hazards.show_everything());
        fence.record(&self.device.raw, commands, value);
        let signals = [vk::SemaphoreSubmitInfo::default()
            .semaphore(fence.semaphore())
            .value(value)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        self.submit(&[], if grows { &signals } else { &[] })?;
        fence.handed_over(value);
        fence.watch(value);
        Ok(())
    }

    pub(in crate::driver) fn wait(&mut self, fence: &Arc<Fence>, value: u64) -> Result<(), Error> {
        self.submit(&[], &[])?;
        fence.wait_until_handed_over(value);
        self.wait_until((fence.semaphore(), value));
        Ok(())
    }

    pub(in crate::driver) fn wait_until(&mut self, (timeline, value): (vk::Semaphore, u64)) {
        self.waits.push(
            vk::SemaphoreSubmitInfo::default()
                .semaphore(timeline)
                .value(value)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
        );
    }

    pub(in crate::driver) fn discard(&mut self, garbage: Garbage) {
        if let Garbage::Resource(resource) = &garbage {
            let is_in_use = resource.last_use() >= self.since;
            if resource.following.is_some()
                && is_in_use
                && let Err(error) = self.submit(&[], &[])
            {
                tracing::error!("failed to hand over the last use of a texture: {error}");
            }
            self.followed
                .retain(|followed| !std::ptr::eq(*followed, &raw const **resource));
        }
        self.garbage.push_back((self.submission(), garbage));
    }

    pub(in crate::driver) fn collect(&mut self) {
        let finished = self.timeline.finished();
        while let Some((count, _)) = self.garbage.front()
            && *count <= finished
            && let Some((_, garbage)) = self.garbage.pop_front()
        {
            let device = self.device;
            match garbage {
                Garbage::Resource(resource) => resource.destroy(device),
                Garbage::Picture(side) => side.destroy(device),
                Garbage::Storage(storage) => storage.destroy(device),
                Garbage::ShaderView(view) => view.destroy(device),
                Garbage::TargetView(view) => view.destroy(device),
                Garbage::Shader(shader) => drop(shader),
                Garbage::Launches(launches) => drop(launches),
                Garbage::Query(query) => query.destroy(device, &mut self.counters),
                Garbage::Pipeline(pipeline) => unsafe {
                    device.raw.destroy_pipeline(pipeline, None);
                },
                Garbage::View(view) => unsafe { device.raw.destroy_image_view(view, None) },
            }
        }
    }

    pub(in crate::driver) fn close(&mut self) {
        match self.submit(&[], &[]) {
            Ok(count) => self.timeline.wait(count),
            Err(error) => tracing::error!("failed to finish device: {error}"),
        }
        let everything = self.timeline.submitted();
        for (count, _) in &mut self.garbage {
            *count = everything;
        }
        self.collect();
        self.pipelines.destroy(self.device);
        self.counters.destroy(self.device);
        for (_, recording) in self.waiting.drain(..) {
            unsafe { self.device.raw.destroy_command_pool(recording.pool, None) };
        }
    }
}
