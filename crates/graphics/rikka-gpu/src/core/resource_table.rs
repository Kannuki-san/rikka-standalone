use std::sync::Arc;

use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::core::device::RenderDevice;
use crate::core::heap::{ImageDescriptor, Region, STORAGE_SLOTS, TEXTURE_SLOTS};
use crate::core::image::{GpuImage, ImageAccess, color_subresource_range};
use crate::core::placed_slots::{PLACED_SLOTS, PlacedSlots};
use crate::error::{Error, Result, Store};

/// When a slot no frame has drawn with was last used.
pub const NEVER_USED: u64 = 0;

struct SlotAllocator {
    what: &'static str,
    capacity: u32,
    next: u32,
    free: Vec<u32>,
    pending: Vec<(u64, u32)>,
}

impl SlotAllocator {
    fn new(what: &'static str, capacity: u32, reserved: u32) -> Self {
        Self {
            what,
            capacity,
            next: reserved,
            free: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn allocate(&mut self) -> Result<u32> {
        if let Some(slot) = self.free.pop() {
            return Ok(slot);
        }
        if self.next >= self.capacity {
            return Err(Error::Full(Store::Table {
                what: self.what,
                slots: self.capacity,
            }));
        }
        let slot = self.next;
        self.next += 1;
        Ok(slot)
    }

    fn release(&mut self, slot: u32, retire: u64) {
        self.pending.push((retire, slot));
    }

    /// Frees what was released before `completed` and tells which slots.
    fn collect(&mut self, completed: u64) -> &[u32] {
        let before = self.free.len();
        let free = &mut self.free;
        self.pending.retain(|&(retire, slot)| {
            let is_waiting = retire > completed;
            if !is_waiting {
                free.push(slot);
            }
            is_waiting
        });
        &self.free[before..]
    }
}

#[derive(Clone)]
pub struct TextureSlots(Arc<Mutex<SlotAllocator>>);

impl TextureSlots {
    pub(crate) fn reserve(&self) -> Result<u32> {
        self.0.lock().allocate()
    }

    /// Takes a slot back that no frame has drawn with.
    pub(crate) fn release_unused(&self, slot: u32) {
        self.0.lock().release(slot, NEVER_USED);
    }
}

/// Hands out the slots of the heap the renderers draw with. A slot nothing
/// holds shows a magenta texel.
pub struct ResourceTable {
    device: Arc<RenderDevice>,
    textures: TextureSlots,
    storage_images: SlotAllocator,
    placed: PlacedSlots,
    fallback: Fallback,
    fallback_storage: Fallback,
}

/// What a slot shows while nothing holds it.
struct Fallback {
    image: GpuImage,
    descriptor: ImageDescriptor,
}

impl Fallback {
    fn new(device: &RenderDevice, region: Region, image: GpuImage) -> Result<Self> {
        let descriptor = device.heap().describe(region, &image.described())?;
        Ok(Self { image, descriptor })
    }

    fn show_in(&self, device: &RenderDevice, slots: impl IntoIterator<Item = u32>) {
        for slot in slots {
            device.heap().put_image(&self.descriptor, slot);
        }
    }
}

impl ResourceTable {
    pub(crate) fn new(device: Arc<RenderDevice>) -> Result<Self> {
        if !device.heap().claim_table() {
            return Err(Error::Invalid(
                "a device draws for one renderer at a time".to_owned(),
            ));
        }
        Self::fill(&device).inspect_err(|_| device.heap().release_table())
    }

    fn fill(device: &Arc<RenderDevice>) -> Result<Self> {
        let single = vk::Extent2D {
            width: 1,
            height: 1,
        };
        let fallback = GpuImage::new(
            device.clone(),
            "rikka.fallback",
            single,
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
        )?;
        let fallback_storage = GpuImage::new(
            device.clone(),
            "rikka.fallback_storage",
            single,
            vk::Format::R32G32B32A32_SFLOAT,
            vk::ImageUsageFlags::STORAGE,
        )?;
        let placed = PlacedSlots::new(device.clone())?;
        let fallback = Fallback::new(device, Region::Textures, fallback)?;
        let fallback_storage = Fallback::new(device, Region::Storage, fallback_storage)?;
        fallback.show_in(device, 0..TEXTURE_SLOTS);
        fallback_storage.show_in(device, 0..STORAGE_SLOTS);
        device.heap().write_placed(placed.range())?;
        let textures = SlotAllocator::new("texture", TEXTURE_SLOTS, PLACED_SLOTS);
        Ok(Self {
            device: device.clone(),
            textures: TextureSlots(Arc::new(Mutex::new(textures))),
            storage_images: SlotAllocator::new("storage image", STORAGE_SLOTS, 0),
            placed,
            fallback,
            fallback_storage,
        })
    }

    pub(crate) fn prepare(&mut self, cmd: vk::CommandBuffer, frame_slot: usize) {
        self.placed.begin(frame_slot);
        let fallback = &mut self.fallback.image;
        if fallback.access() == ImageAccess::TABLE_SAMPLED {
            return;
        }
        fallback.barrier_to(cmd, ImageAccess::TRANSFER_DST);
        let magenta = vk::ClearColorValue {
            float32: [1.0, 0.0, 1.0, 1.0],
        };
        unsafe {
            self.device.handle().cmd_clear_color_image(
                cmd,
                fallback.handle(),
                vk::ImageLayout::GENERAL,
                &magenta,
                &[color_subresource_range()],
            );
        }
        fallback.barrier_to(cmd, ImageAccess::TABLE_SAMPLED);
        self.fallback_storage
            .image
            .barrier_to(cmd, ImageAccess::COMPUTE_STORAGE);
    }

    pub(crate) fn texture_slots(&self) -> TextureSlots {
        self.textures.clone()
    }

    /// A slot shaders sample an image by.
    pub fn allocate(&mut self, view: &vk::ImageViewCreateInfo<'_>) -> Result<u32> {
        let slot = self.textures.reserve()?;
        self.bind_reserved(slot, view)
            .inspect_err(|_| self.textures.release_unused(slot))?;
        Ok(slot)
    }

    pub(crate) fn bind_reserved(
        &mut self,
        slot: u32,
        view: &vk::ImageViewCreateInfo<'_>,
    ) -> Result<()> {
        self.device.heap().write_image(Region::Textures, slot, view)
    }

    /// A slot of this frame for an image only `extent` of which counts.
    pub fn place(
        &mut self,
        view: &vk::ImageViewCreateInfo<'_>,
        extent: vk::Extent2D,
    ) -> Result<u32> {
        let slot = self.placed.take(extent)?;
        self.bind_reserved(slot, view)?;
        Ok(slot)
    }

    /// A slot shaders write an image by.
    pub fn allocate_storage(&mut self, view: &vk::ImageViewCreateInfo<'_>) -> Result<u32> {
        let slot = self.storage_images.allocate()?;
        self.device
            .heap()
            .write_image(Region::Storage, slot, view)
            .inspect_err(|_| self.storage_images.release(slot, NEVER_USED))?;
        Ok(slot)
    }

    pub fn release(&mut self, slot: u32, retire: u64) {
        self.textures.0.lock().release(slot, retire);
    }

    pub fn release_storage(&mut self, slot: u32, retire: u64) {
        self.storage_images.release(slot, retire);
    }

    pub(crate) fn collect(&mut self, completed: u64) {
        let mut textures = self.textures.0.lock();
        let freed = textures.collect(completed).iter().copied();
        self.fallback.show_in(&self.device, freed);
        drop(textures);
        let freed = self.storage_images.collect(completed).iter().copied();
        self.fallback_storage.show_in(&self.device, freed);
    }
}

impl Drop for ResourceTable {
    fn drop(&mut self) {
        self.device.heap().release_table();
    }
}

impl std::fmt::Debug for TextureSlots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureSlots").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ResourceTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceTable").finish_non_exhaustive()
    }
}
