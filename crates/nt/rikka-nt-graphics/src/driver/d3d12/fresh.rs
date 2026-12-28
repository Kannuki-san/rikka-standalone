use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use rikka_sync::Mutex;

use super::heap::{Bytes, Contained, Resource};
use super::list::EVERYTHING;
use crate::gpu::{Device, Error, Format, Timeline, blank_image, first_layout};

struct Picture {
    range: vk::ImageSubresourceRange,
    format: Format,
    is_blank: bool,
}

struct Fresh {
    pictures: BTreeMap<vk::Image, Picture>,
    bytes: BTreeMap<u64, Bytes>,
    used: VecDeque<(u64, vk::CommandBuffer)>,
    pool: vk::CommandPool,
}

static FRESH: Mutex<Fresh> = Mutex::new(Fresh {
    pictures: BTreeMap::new(),
    bytes: BTreeMap::new(),
    used: VecDeque::new(),
    pool: vk::CommandPool::null(),
});
static HAS_ANY: AtomicBool = AtomicBool::new(false);
static TIMELINE: OnceLock<Timeline> = OnceLock::new();

pub(super) fn timeline() -> Option<&'static Timeline> {
    TIMELINE.get()
}

pub(super) fn welcome(resource: &Resource, is_blank: bool) {
    let mut fresh = FRESH.lock();
    match &resource.contained {
        Contained::Texture(texture) => {
            let picture = Picture {
                range: texture.whole(),
                format: texture.format,
                is_blank,
            };
            fresh.pictures.insert(texture.image, picture);
        }
        Contained::Bytes(bytes) if is_blank => {
            fresh.bytes.insert(bytes.address, *bytes);
        }
        Contained::Bytes(_) => return,
    }
    HAS_ANY.store(true, Ordering::Release);
}

pub(super) fn welcome_bytes(bytes: Bytes) {
    FRESH.lock().bytes.insert(bytes.address, bytes);
    HAS_ANY.store(true, Ordering::Release);
}

pub(super) fn forget(resource: &Resource) {
    forget_from(|fresh| match &resource.contained {
        Contained::Texture(texture) => fresh.pictures.remove(&texture.image).is_some(),
        Contained::Bytes(bytes) => fresh.bytes.remove(&bytes.address).is_some(),
    });
}

pub(super) fn forget_bytes(address: u64) {
    forget_from(|fresh| fresh.bytes.remove(&address).is_some());
}

fn forget_from(remove: impl FnOnce(&mut Fresh) -> bool) {
    if HAS_ANY.load(Ordering::Acquire) && remove(&mut FRESH.lock()) {
        return;
    }
    wait();
}

fn wait() {
    if let Some(timeline) = timeline() {
        timeline.wait(timeline.submitted());
    }
}

pub(super) fn finish(device: &'static Device) -> Result<(), Error> {
    settle(device)?;
    wait();
    Ok(())
}

pub(super) fn settle(device: &'static Device) -> Result<u64, Error> {
    if HAS_ANY.load(Ordering::Acquire) {
        let mut fresh = FRESH.lock();
        HAS_ANY.store(false, Ordering::Release);
        fresh.settle(device)?;
    }
    Ok(timeline().map_or(0, Timeline::submitted))
}

impl Fresh {
    fn settle(&mut self, device: &'static Device) -> Result<(), Error> {
        let pictures = std::mem::take(&mut self.pictures);
        let bytes = std::mem::take(&mut self.bytes);
        if pictures.is_empty() && bytes.is_empty() {
            return Ok(());
        }
        let timeline = if let Some(timeline) = timeline() {
            timeline
        } else {
            let made = Timeline::new(device)?;
            TIMELINE.get_or_init(|| made)
        };
        let raw = &device.raw;
        let commands = self.commands(device, timeline)?;
        let information = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        unsafe { raw.begin_command_buffer(commands, &information)? };
        let layouts: Vec<_> = pictures
            .iter()
            .map(|(image, picture)| first_layout(*image, picture.range))
            .collect();
        let dependency = vk::DependencyInfo::default().image_memory_barriers(&layouts);
        unsafe { raw.cmd_pipeline_barrier2(commands, &dependency) };
        for (image, picture) in pictures.iter().filter(|(_, picture)| picture.is_blank) {
            blank_image(raw, commands, *image, picture.range, picture.format);
        }
        for bytes in bytes.values() {
            const WORD_LEN: u64 = 4;
            let len = bytes.len.next_multiple_of(WORD_LEN);
            unsafe { raw.cmd_fill_buffer(commands, bytes.buffer, bytes.offset, len, 0) };
        }
        let everything = [EVERYTHING];
        let dependency = vk::DependencyInfo::default().memory_barriers(&everything);
        unsafe {
            raw.cmd_pipeline_barrier2(commands, &dependency);
            raw.end_command_buffer(commands)?;
        }
        let count = timeline.submit(commands, &[], &[])?;
        self.used.push_back((count, commands));
        Ok(())
    }

    fn commands(
        &mut self,
        device: &Device,
        timeline: &Timeline,
    ) -> Result<vk::CommandBuffer, Error> {
        let is_free = |(count, _): &(u64, vk::CommandBuffer)| timeline.is_finished(*count);
        if self.used.front().is_some_and(is_free)
            && let Some((_, commands)) = self.used.pop_front()
        {
            return Ok(commands);
        }
        if self.pool == vk::CommandPool::null() {
            let information = vk::CommandPoolCreateInfo::default()
                .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                .queue_family_index(device.family);
            self.pool = unsafe { device.raw.create_command_pool(&information, None)? };
        }
        let information = vk::CommandBufferAllocateInfo::default()
            .command_pool(self.pool)
            .command_buffer_count(1);
        Ok(unsafe { device.raw.allocate_command_buffers(&information)? }[0])
    }
}
