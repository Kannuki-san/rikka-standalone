use std::collections::{HashMap, HashSet, VecDeque};
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rikka_nt_graphics::{Backing, Held, Progress, Shared, SharedFence, SharedSignal};
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::device::Device;

const WORD_LEN: u64 = size_of::<u64>() as u64;
const OF_FILE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;

#[derive(Debug)]
struct Word {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: u64,
}

impl Word {
    fn exported(device: &Device) -> Result<(Self, Backing), vk::Result> {
        use vk::MemoryPropertyFlags as Properties;
        const WANTED: Properties = Properties::HOST_VISIBLE
            .union(Properties::HOST_COHERENT)
            .union(Properties::HOST_CACHED);
        let raw = &device.raw;
        let buffer = Self::buffer(raw)?;
        let needed = unsafe { raw.get_buffer_memory_requirements(buffer) };
        let kind = device
            .memory_types
            .find_type(needed.memory_type_bits, WANTED)
            .ok_or(vk::Result::ERROR_OUT_OF_HOST_MEMORY)
            .inspect_err(|_| unsafe { raw.destroy_buffer(buffer) })?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(OF_FILE);
        let memory = Self::allocated(raw, buffer, needed.size, kind, &mut export)?;
        let word = Self::mapped(raw, buffer, memory)?;
        let request = vk::MemoryGetFdInfoKHR::default()
            .memory(word.memory)
            .handle_type(OF_FILE);
        let file =
            unsafe { device.raw.get_memory_fd(&request) }.inspect_err(|_| word.destroy(raw))?;
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        Ok((word, Backing::new(file, needed.size, kind, false)))
    }

    fn imported(device: &Device, backing: &Backing) -> Result<Self, vk::Result> {
        let raw = &device.raw;
        let file = backing
            .file()
            .map_err(|_| vk::Result::ERROR_INVALID_EXTERNAL_HANDLE)?;
        let buffer = Self::buffer(raw)?;
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(OF_FILE)
            .fd(file.as_raw_fd());
        let memory = Self::allocated(raw, buffer, backing.len, backing.kind, &mut import)?;
        let _ = file.into_raw_fd();
        Self::mapped(raw, buffer, memory)
    }

    fn buffer(raw: &rikka_vulkan::Device) -> Result<vk::Buffer, vk::Result> {
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(OF_FILE);
        let information = vk::BufferCreateInfo::default()
            .size(WORD_LEN)
            .usage(vk::BufferUsageFlags::TRANSFER_DST)
            .push_next(&mut external);
        unsafe { raw.create_buffer(&information) }
    }

    fn allocated(
        raw: &rikka_vulkan::Device,
        buffer: vk::Buffer,
        len: u64,
        kind: u32,
        sharing: &mut impl for<'a> vk::Extends<vk::MemoryAllocateInfo<'a>>,
    ) -> Result<vk::DeviceMemory, vk::Result> {
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(len)
            .memory_type_index(kind)
            .push_next(sharing);
        unsafe { raw.allocate_memory(&allocation) }
            .inspect_err(|_| unsafe { raw.destroy_buffer(buffer) })
    }

    fn mapped(
        raw: &rikka_vulkan::Device,
        buffer: vk::Buffer,
        memory: vk::DeviceMemory,
    ) -> Result<Self, vk::Result> {
        let mapped = unsafe {
            raw.bind_buffer_memory(buffer, memory, 0).and_then(|()| {
                raw.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            })
        };
        match mapped {
            Ok(mapped) => Ok(Self {
                buffer,
                memory,
                mapped: mapped as u64,
            }),
            Err(error) => {
                unsafe {
                    raw.destroy_buffer(buffer);
                    raw.free_memory(memory);
                }
                Err(error)
            }
        }
    }

    fn write(&self, value: u64) {
        unsafe { &*(self.mapped as *const AtomicU64) }.store(value, Ordering::Release);
    }

    fn destroy(&self, raw: &rikka_vulkan::Device) {
        unsafe {
            raw.destroy_buffer(self.buffer);
            raw.free_memory(self.memory);
        }
    }
}

#[derive(Debug)]
struct Fence {
    shared: Held<SharedFence>,
    timeline: vk::Semaphore,
    word: Word,
}

#[derive(Debug)]
pub(crate) struct Signal {
    semaphore: vk::Semaphore,
    pub(crate) timeline: vk::Semaphore,
    value: u64,
    buffer: vk::Buffer,
}

#[derive(Debug, Default)]
struct Commands {
    pool: vk::CommandPool,
    used: VecDeque<(vk::CommandBuffer, vk::Semaphore, u64)>,
}

#[derive(Debug, Default)]
pub(crate) struct Fences {
    known: Mutex<HashMap<vk::Semaphore, Fence>>,
    timelines: Mutex<HashSet<vk::Semaphore>>,
    commands: Mutex<HashMap<u32, Commands>>,
    is_used: AtomicBool,
}

fn is_timeline(asked: &vk::SemaphoreCreateInfo<'_>) -> bool {
    let kind = unsafe { crate::chain::chained::<vk::SemaphoreTypeCreateInfo<'_>>(asked.p_next) };
    kind.is_some_and(|kind| kind.semaphore_type == vk::SemaphoreType::TIMELINE)
}

impl Fences {
    pub(crate) fn is_used(&self) -> bool {
        self.is_used.load(Ordering::Acquire)
    }

    fn add(&self, semaphore: vk::Semaphore, fence: Fence) {
        self.known.lock().insert(semaphore, fence);
        self.is_used.store(true, Ordering::Release);
    }

    pub(crate) fn made(&self, semaphore: vk::Semaphore, asked: &vk::SemaphoreCreateInfo<'_>) {
        if is_timeline(asked) {
            self.timelines.lock().insert(semaphore);
        }
    }

    pub(crate) fn offer(
        &self,
        device: &Device,
        semaphore: vk::Semaphore,
    ) -> Result<(), vk::Result> {
        if !self.timelines.lock().contains(&semaphore) {
            return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
        }
        let request = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD);
        let file = unsafe { device.raw.get_semaphore_fd(&request)? };
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        let value = unsafe { device.raw.get_semaphore_counter_value(semaphore)? };
        let (word, backing) = Word::exported(device)?;
        word.write(value);
        let shared = Shared::new(|| SharedFence {
            timeline: SharedSignal::new(file),
            word: backing,
            progress: Progress::new(value),
        });
        let fence = Fence {
            shared: shared.hold(),
            timeline: semaphore,
            word,
        };
        self.add(semaphore, fence);
        Ok(())
    }

    pub(crate) fn import(
        &self,
        device: &Device,
        semaphore: vk::Semaphore,
        shared: &Shared<SharedFence>,
    ) -> Result<(), vk::Result> {
        let raw = &device.raw;
        let timeline = if self.timelines.lock().contains(&semaphore) {
            semaphore
        } else {
            let mut kind =
                vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
            let information = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
            unsafe { raw.create_semaphore(&information)? }
        };
        let word = device
            .bring_semaphore(timeline, &shared.timeline)
            .and_then(|()| Word::imported(device, &shared.word))
            .inspect_err(|_| {
                if timeline != semaphore {
                    unsafe { raw.destroy_semaphore(timeline) };
                }
            })?;
        let fence = Fence {
            shared: shared.hold(),
            timeline,
            word,
        };
        self.add(semaphore, fence);
        Ok(())
    }

    pub(crate) fn shared(&self, semaphore: vk::Semaphore) -> Option<Shared<SharedFence>> {
        self.known.lock().get(&semaphore)?.shared.get()
    }

    pub(crate) fn forget(&self, raw: &rikka_vulkan::Device, semaphore: vk::Semaphore) {
        self.timelines.lock().remove(&semaphore);
        if let Some(fence) = self.known.lock().remove(&semaphore) {
            fence.word.destroy(raw);
            if fence.timeline != semaphore {
                unsafe { raw.destroy_semaphore(fence.timeline) };
            }
        }
    }

    pub(crate) fn timeline(&self, semaphore: vk::Semaphore) -> Option<vk::Semaphore> {
        Some(self.known.lock().get(&semaphore)?.timeline)
    }

    pub(crate) fn signal(&self, semaphore: vk::Semaphore, value: u64) -> Option<Signal> {
        let known = self.known.lock();
        let fence = known.get(&semaphore)?;
        Some(Signal {
            semaphore,
            timeline: fence.timeline,
            value,
            buffer: fence.word.buffer,
        })
    }

    pub(crate) fn handed_over(&self, signal: &Signal) {
        if let Some(shared) = self.shared(signal.semaphore) {
            shared.progress.raise(signal.value);
        }
    }

    pub(crate) fn show(&self, semaphore: vk::Semaphore, value: u64) {
        if let Some(fence) = self.known.lock().get(&semaphore) {
            fence.word.write(value);
        }
    }

    pub(crate) fn record(
        &self,
        device: &Device,
        family: u32,
        signal: &Signal,
    ) -> Result<vk::CommandBuffer, vk::Result> {
        let (raw, replaced) = (&device.raw, &device.replaced);
        let mut all = self.commands.lock();
        let of_family = all.entry(family).or_default();
        if of_family.pool.is_null() {
            let information = vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                .queue_family_index(family);
            of_family.pool = unsafe { raw.create_command_pool(&information)? };
        }
        let is_free = of_family.used.front().is_some_and(|(_, timeline, value)| {
            let reached = unsafe { raw.get_semaphore_counter_value(*timeline) };
            reached.is_ok_and(|reached| reached >= *value)
        });
        let commands = if is_free && let Some((commands, ..)) = of_family.used.pop_front() {
            commands
        } else {
            let information = vk::CommandBufferAllocateInfo::default()
                .command_pool(of_family.pool)
                .command_buffer_count(1);
            let allocated = unsafe { raw.allocate_command_buffers(&information)? };
            allocated[0]
        };
        let everything = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
        let seen = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::HOST_READ)];
        let begin = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        unsafe {
            raw.begin_command_buffer(commands, &begin)?;
            replaced.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &everything,
                &[],
                &[],
            );
            replaced.cmd_update_buffer(commands, signal.buffer, 0, &signal.value.to_le_bytes());
            replaced.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &seen,
                &[],
                &[],
            );
            raw.end_command_buffer(commands)?;
        }
        of_family
            .used
            .push_back((commands, signal.timeline, signal.value));
        Ok(commands)
    }

    pub(crate) fn destroy(&self, raw: &rikka_vulkan::Device) {
        for commands in self.commands.lock().values() {
            unsafe { raw.destroy_command_pool(commands.pool) };
        }
    }
}
