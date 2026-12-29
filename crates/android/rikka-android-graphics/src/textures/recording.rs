use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_android_textures::Copy;
use rikka_sync::{Mutex, RwLock};
use rikka_vulkan::vk;

use crate::device::{Device, device};

struct Recording {
    device: Arc<Device>,
    pool: u64,
    bound: Mutex<Bound>,
}

#[derive(Default)]
struct Bound {
    pipeline: vk::Pipeline,
    sets: Vec<BoundSets>,
}

struct BoundSets {
    layout: vk::PipelineLayout,
    first: u32,
    sets: Vec<vk::DescriptorSet>,
    offsets: Vec<u32>,
}

impl BoundSets {
    fn is_inside(&self, other: &Self) -> bool {
        let end = |bound: &Self| bound.first as usize + bound.sets.len();
        other.first <= self.first && end(self) <= end(other)
    }
}

static RECORDINGS: RwLock<Option<HashMap<u64, Arc<Recording>>>> = RwLock::new(None);
static CHANGES: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static LAST: RefCell<Option<(u64, u64, Arc<Recording>)>> = const { RefCell::new(None) };
}

fn recording(commands: vk::CommandBuffer) -> Option<Arc<Recording>> {
    let (commands, changes) = (commands.as_raw(), CHANGES.load(Ordering::Acquire));
    LAST.with_borrow_mut(|last| {
        if let Some((known, since, recording)) = last
            && *known == commands
            && *since == changes
        {
            return Some(Arc::clone(recording));
        }
        let found = RECORDINGS.read().as_ref()?.get(&commands).cloned()?;
        *last = Some((commands, changes, Arc::clone(&found)));
        Some(found)
    })
}

fn change(change: impl FnOnce(&mut HashMap<u64, Arc<Recording>>)) {
    change(RECORDINGS.write().get_or_insert_with(HashMap::new));
    CHANGES.fetch_add(1, Ordering::Release);
}

pub(super) unsafe extern "system" fn allocate(
    handle: vk::Device,
    information: *const vk::CommandBufferAllocateInfo<'_>,
    out: *mut vk::CommandBuffer,
) -> vk::Result {
    let Some(device) = device(handle) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    let result = unsafe {
        (device.fns.commands().allocate_command_buffers)(handle, information.cast(), out)
    };
    if result == vk::Result::SUCCESS {
        let given = unsafe { &*information };
        let made = unsafe { std::slice::from_raw_parts(out, given.command_buffer_count as usize) };
        change(|recordings| {
            for commands in made {
                let recording = Recording {
                    device: Arc::clone(&device),
                    pool: given.command_pool.as_raw(),
                    bound: Mutex::default(),
                };
                recordings.insert(commands.as_raw(), Arc::new(recording));
            }
        });
    }
    result
}

pub(super) unsafe extern "system" fn free(
    handle: vk::Device,
    pool: vk::CommandPool,
    count: u32,
    all: *const vk::CommandBuffer,
) {
    let Some(device) = device(handle) else {
        return;
    };
    if count > 0 {
        let gone = unsafe { std::slice::from_raw_parts(all, count as usize) };
        change(|recordings| {
            for commands in gone {
                recordings.remove(&commands.as_raw());
            }
        });
    }
    unsafe { (device.fns.commands().free_command_buffers)(handle, pool, count, all) };
}

pub(super) unsafe extern "system" fn destroy_pool(
    handle: vk::Device,
    pool: vk::CommandPool,
    _: *const c_void,
) {
    let Some(device) = device(handle) else {
        return;
    };
    change(|recordings| recordings.retain(|_, recording| recording.pool != pool.as_raw()));
    unsafe { device.fns.destroy_command_pool(pool) };
}

pub(super) unsafe extern "system" fn begin(
    commands: vk::CommandBuffer,
    information: *const vk::CommandBufferBeginInfo<'_>,
) -> vk::Result {
    let Some(recording) = recording(commands) else {
        return vk::Result::ERROR_DEVICE_LOST;
    };
    *recording.bound.lock() = Bound::default();
    unsafe { (recording.device.fns.commands().begin_command_buffer)(commands, information.cast()) }
}

pub(super) unsafe extern "system" fn bind_pipeline(
    commands: vk::CommandBuffer,
    point: vk::PipelineBindPoint,
    pipeline: vk::Pipeline,
) {
    let Some(recording) = recording(commands) else {
        return;
    };
    if point == vk::PipelineBindPoint::COMPUTE {
        recording.bound.lock().pipeline = pipeline;
    }
    unsafe {
        recording
            .device
            .fns
            .cmd_bind_pipeline(commands, point, pipeline)
    };
}

pub(super) unsafe extern "system" fn bind_sets(
    commands: vk::CommandBuffer,
    point: vk::PipelineBindPoint,
    layout: vk::PipelineLayout,
    first: u32,
    count: u32,
    sets: *const vk::DescriptorSet,
    offset_count: u32,
    offsets: *const u32,
) {
    let Some(recording) = recording(commands) else {
        return;
    };
    if point == vk::PipelineBindPoint::COMPUTE && count > 0 {
        let new = BoundSets {
            layout,
            first,
            sets: unsafe { std::slice::from_raw_parts(sets, count as usize) }.to_vec(),
            offsets: match offset_count {
                0 => Vec::new(),
                len => unsafe { std::slice::from_raw_parts(offsets, len as usize) }.to_vec(),
            },
        };
        let known = &mut recording.bound.lock().sets;
        known.retain(|known| !known.is_inside(&new));
        known.push(new);
    }
    unsafe {
        (recording
            .device
            .replaced
            .commands()
            .cmd_bind_descriptor_sets)(
            commands,
            point,
            layout,
            first,
            count,
            sets,
            offset_count,
            offsets,
        );
    }
}

impl Recording {
    unsafe fn copy_blocks(
        &self,
        commands: vk::CommandBuffer,
        source: vk::Buffer,
        image: vk::Image,
        layout: vk::ImageLayout,
        regions: impl Iterator<Item = vk::BufferImageCopy>,
    ) -> bool {
        let Some(textures) = &self.device.textures else {
            return false;
        };
        let Some(known) = textures.image(image) else {
            return false;
        };
        let decoder = textures.decoder();
        let fns = &self.device.fns;
        for region in regions {
            let part = region.image_subresource;
            let extent = (region.image_extent.width, region.image_extent.height);
            if extent.0 == 0 || extent.1 == 0 || part.layer_count == 0 {
                continue;
            }
            let copied = known.view(fns, image, part.mip_level).and_then(|view| {
                let copy = Copy {
                    format: known.format,
                    source,
                    start: region.buffer_offset,
                    row_length: region.buffer_row_length,
                    image_height: region.buffer_image_height,
                    image,
                    view,
                    layout,
                    level: part.mip_level,
                    first_layer: part.base_array_layer,
                    layer_count: part.layer_count,
                    origin: (region.image_offset.x as u32, region.image_offset.y as u32),
                    extent,
                };
                unsafe { decoder.copy(fns, commands, &copy) }
            });
            if let Err(error) = copied {
                tracing::error!(%error, format = ?known.format, "failed to decode texture");
            }
        }
        unsafe { self.bind_again(commands) };
        true
    }

    unsafe fn bind_again(&self, commands: vk::CommandBuffer) {
        let bound = self.bound.lock();
        let fns = &self.device.fns;
        let point = vk::PipelineBindPoint::COMPUTE;
        for known in &bound.sets {
            unsafe {
                self.device.replaced.cmd_bind_descriptor_sets(
                    commands,
                    point,
                    known.layout,
                    known.first,
                    &known.sets,
                    &known.offsets,
                );
            }
        }
        if bound.pipeline != vk::Pipeline::null() {
            unsafe { fns.cmd_bind_pipeline(commands, point, bound.pipeline) };
        }
    }
}

pub(super) unsafe extern "system" fn copy(
    commands: vk::CommandBuffer,
    source: vk::Buffer,
    image: vk::Image,
    layout: vk::ImageLayout,
    count: u32,
    regions: *const vk::BufferImageCopy,
) {
    let Some(recording) = recording(commands) else {
        return;
    };
    let all = unsafe { std::slice::from_raw_parts(regions, count as usize) };
    let is_done =
        unsafe { recording.copy_blocks(commands, source, image, layout, all.iter().copied()) };
    if !is_done {
        unsafe {
            recording
                .device
                .fns
                .cmd_copy_buffer_to_image(commands, source, image, layout, all);
        }
    }
}

pub(super) unsafe extern "system" fn copy2(
    commands: vk::CommandBuffer,
    information: *const vk::CopyBufferToImageInfo2<'_>,
) {
    let Some(recording) = recording(commands) else {
        return;
    };
    let given = unsafe { &*information };
    let all = unsafe { std::slice::from_raw_parts(given.p_regions, given.region_count as usize) };
    let plain = all.iter().map(|region| vk::BufferImageCopy {
        buffer_offset: region.buffer_offset,
        buffer_row_length: region.buffer_row_length,
        buffer_image_height: region.buffer_image_height,
        image_subresource: region.image_subresource,
        image_offset: region.image_offset,
        image_extent: region.image_extent,
    });
    let is_done = unsafe {
        recording.copy_blocks(
            commands,
            given.src_buffer,
            given.dst_image,
            given.dst_image_layout,
            plain,
        )
    };
    if !is_done {
        unsafe {
            (recording
                .device
                .replaced
                .commands()
                .cmd_copy_buffer_to_image2)(commands, information.cast())
        };
    }
}
