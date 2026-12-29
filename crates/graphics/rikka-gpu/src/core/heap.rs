use std::ops::Range;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_vulkan::{Device, vk};

use crate::core::memory::{BoundBuffer, DeviceMemory, Placement};
use crate::core::sampler::{SAMPLERS, write_samplers};
use crate::error::Result;

/// How many images shaders of the renderers can sample at once.
pub const TEXTURE_SLOTS: u32 = 16384;

/// How many images shaders of the renderers can write at once.
pub const STORAGE_SLOTS: u32 = 1024;

/// How many images of [`Compute`](crate::Compute) can exist at once.
pub(crate) const COMPUTE_SLOTS: u32 = 8192;

/// How many buffers a shader of set 1 finds behind the address it is pushed.
const PUSHED_BUFFERS: u32 = 16;

const TABLE_SET: u32 = 0;
const PUSHED_SET: u32 = 1;
const COMPUTE_SET: u32 = 2;

/// The parts of the heap that hold images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Textures,
    Storage,
    ComputeReads,
    ComputeWrites,
}

impl Region {
    const ALL: [Self; 4] = [
        Self::Textures,
        Self::Storage,
        Self::ComputeReads,
        Self::ComputeWrites,
    ];

    const fn slots(self) -> u32 {
        match self {
            Self::Textures => TEXTURE_SLOTS,
            Self::Storage => STORAGE_SLOTS,
            Self::ComputeReads | Self::ComputeWrites => COMPUTE_SLOTS,
        }
    }

    const fn descriptor(self) -> vk::DescriptorType {
        match self {
            Self::Textures | Self::ComputeReads => vk::DescriptorType::SAMPLED_IMAGE,
            Self::Storage | Self::ComputeWrites => vk::DescriptorType::STORAGE_IMAGE,
        }
    }

    const fn usage(self) -> vk::ImageUsageFlags {
        match self {
            Self::Textures | Self::ComputeReads => vk::ImageUsageFlags::SAMPLED,
            Self::Storage | Self::ComputeWrites => vk::ImageUsageFlags::STORAGE,
        }
    }

    const fn binding(self) -> (u32, u32) {
        match self {
            Self::Textures => (TABLE_SET, 0),
            Self::Storage => (TABLE_SET, 2),
            Self::ComputeReads => (COMPUTE_SET, 0),
            Self::ComputeWrites => (COMPUTE_SET, 1),
        }
    }

    /// The first slot of the region among all slots for images.
    fn first(self) -> u32 {
        let before = Self::ALL.into_iter().take_while(|region| *region != self);
        before.map(Self::slots).sum()
    }
}

const IMAGE_SLOTS: u32 = TEXTURE_SLOTS + STORAGE_SLOTS + 2 * COMPUTE_SLOTS;

const SAMPLER_BINDING: u32 = 1;
const PLACED_BINDING: u32 = 3;

/// The descriptors of a device, in memory shaders read them from.
///
/// Every pipeline sees the same heap the same way. Set 0 is the table of the
/// renderers: sampled images, samplers, storage images and the extents of
/// placed images. Set 1 holds buffers whose addresses stand behind the address
/// at the start of the pushed data. Set 2 holds the images of compute work, to
/// read and to write.
pub(crate) struct DescriptorHeap {
    device: Device,
    resources: Store,
    samplers: Store,
    image_stride: u64,
    placed_offset: u64,
    buffer_descriptor: u64,
    mappings: Vec<vk::DescriptorSetAndBindingMappingEXT<'static>>,
    is_claimed: AtomicBool,
}

/// How shaders see one image, ready to be put into slots of a region.
pub(crate) struct ImageDescriptor {
    region: Region,
    bytes: Vec<u8>,
}

struct Store {
    buffer: BoundBuffer,
    len: u64,
    reserved: Range<u64>,
}

impl Store {
    fn new(
        memory: &DeviceMemory,
        name: &str,
        used: u64,
        reserved: u64,
        alignment: u64,
    ) -> Result<Self> {
        let start = used.next_multiple_of(alignment);
        let len = (start + reserved).next_multiple_of(alignment);
        let mut usage = vk::BufferUsageFlags2CreateInfo::default().usage(
            vk::BufferUsageFlags2::DESCRIPTOR_HEAP_EXT
                | vk::BufferUsageFlags2::SHADER_DEVICE_ADDRESS,
        );
        let info = vk::BufferCreateInfo::default()
            .size(len)
            .push_next(&mut usage);
        Ok(Self {
            buffer: memory.create_buffer(name, &info, Placement::Upload)?,
            len,
            reserved: start..start + reserved,
        })
    }

    fn at(&self, offset: u64) -> NonNull<u8> {
        let start = self
            .buffer
            .allocation
            .mapped()
            .expect("memory of heaps is host-visible");
        unsafe { start.add(offset as usize) }
    }

    fn place(&self, offset: u64, len: u64) -> vk::HostAddressRangeEXT<'static> {
        vk::HostAddressRangeEXT {
            address: self.at(offset).as_ptr().cast(),
            size: len as usize,
            ..Default::default()
        }
    }

    fn binding(&self) -> vk::BindHeapInfoEXT<'static> {
        vk::BindHeapInfoEXT::default()
            .heap_range(vk::DeviceAddressRangeKHR {
                address: self.buffer.address,
                size: self.len,
            })
            .reserved_range_offset(self.reserved.start)
            .reserved_range_size(self.reserved.end - self.reserved.start)
    }
}

impl DescriptorHeap {
    pub(crate) fn new(
        device: &Device,
        memory: &DeviceMemory,
        limits: &vk::PhysicalDeviceDescriptorHeapPropertiesEXT<'_>,
        max_anisotropy: f32,
    ) -> Result<Self> {
        let image_stride = limits
            .image_descriptor_size
            .next_multiple_of(limits.image_descriptor_alignment);
        let sampler_stride = limits
            .sampler_descriptor_size
            .next_multiple_of(limits.sampler_descriptor_alignment);
        let placed_offset = (u64::from(IMAGE_SLOTS) * image_stride)
            .next_multiple_of(limits.buffer_descriptor_alignment);
        let resources = Store::new(
            memory,
            "rikka.heap.resources",
            placed_offset + limits.buffer_descriptor_size,
            limits.min_resource_heap_reserved_range,
            limits.resource_heap_alignment,
        )?;
        let samplers = Store::new(
            memory,
            "rikka.heap.samplers",
            u64::from(SAMPLERS) * sampler_stride,
            limits.min_sampler_heap_reserved_range,
            limits.sampler_heap_alignment,
        );
        let samplers = match samplers {
            Ok(samplers) => samplers,
            Err(error) => {
                unsafe { memory.destroy_buffer(resources.buffer) };
                return Err(error);
            }
        };
        let heap = Self {
            device: device.clone(),
            resources,
            samplers,
            image_stride,
            placed_offset,
            buffer_descriptor: limits.buffer_descriptor_size,
            mappings: mappings(image_stride, sampler_stride, placed_offset),
            is_claimed: AtomicBool::new(false),
        };
        let places: [_; SAMPLERS as usize] = std::array::from_fn(|slot| {
            let offset = slot as u64 * sampler_stride;
            heap.samplers.place(offset, sampler_stride)
        });
        match write_samplers(device, max_anisotropy, &places) {
            Ok(()) => Ok(heap),
            Err(error) => {
                unsafe { heap.destroy(memory) };
                Err(error)
            }
        }
    }

    pub(crate) unsafe fn destroy(self, memory: &DeviceMemory) {
        unsafe {
            memory.destroy_buffer(self.resources.buffer);
            memory.destroy_buffer(self.samplers.buffer);
        }
    }

    /// Where shaders find what they declare by set and binding.
    pub(crate) fn mappings(&self) -> &[vk::DescriptorSetAndBindingMappingEXT<'static>] {
        &self.mappings
    }

    /// Makes the heap the one of everything recorded into `cmd` from here on.
    pub(crate) fn bind(&self, cmd: vk::CommandBuffer) {
        unsafe {
            self.device
                .cmd_bind_sampler_heap(cmd, &self.samplers.binding());
            self.device
                .cmd_bind_resource_heap(cmd, &self.resources.binding());
        }
    }

    /// Lets one table hand out the slots for textures, until it gives them back.
    pub(crate) fn claim_table(&self) -> bool {
        !self.is_claimed.swap(true, Ordering::AcqRel)
    }

    pub(crate) fn release_table(&self) {
        self.is_claimed.store(false, Ordering::Release);
    }

    /// How shaders of a region see an image.
    pub(crate) fn describe(
        &self,
        region: Region,
        view: &vk::ImageViewCreateInfo<'_>,
    ) -> Result<ImageDescriptor> {
        let mut bytes = vec![0; self.image_stride as usize];
        let place = vk::HostAddressRangeEXT::default().address(&mut bytes);
        self.write_view(region, view, place)?;
        Ok(ImageDescriptor { region, bytes })
    }

    /// Puts an image into a slot no work in flight reads.
    pub(crate) fn put_image(&self, image: &ImageDescriptor, slot: u32) {
        let place = self.resources.at(self.offset_of(image.region, slot));
        let bytes = NonNull::from(image.bytes.as_slice());
        unsafe { place.copy_from_nonoverlapping(bytes.cast(), image.bytes.len()) };
    }

    /// [`Self::describe`] and [`Self::put_image`] for an image of one slot.
    pub(crate) fn write_image(
        &self,
        region: Region,
        slot: u32,
        view: &vk::ImageViewCreateInfo<'_>,
    ) -> Result<()> {
        let offset = self.offset_of(region, slot);
        let place = self.resources.place(offset, self.image_stride);
        self.write_view(region, view, place)
    }

    /// Tells shaders where the extents of placed images are.
    pub(crate) fn write_placed(&self, extents: vk::DeviceAddressRangeKHR) -> Result<()> {
        let data = vk::ResourceDescriptorDataEXT {
            p_address_range: &raw const extents,
        };
        let place = self
            .resources
            .place(self.placed_offset, self.buffer_descriptor);
        self.write(vk::DescriptorType::STORAGE_BUFFER, data, place)
    }

    fn offset_of(&self, region: Region, slot: u32) -> u64 {
        assert!(slot < region.slots());
        u64::from(region.first() + slot) * self.image_stride
    }

    fn write_view(
        &self,
        region: Region,
        view: &vk::ImageViewCreateInfo<'_>,
        place: vk::HostAddressRangeEXT<'_>,
    ) -> Result<()> {
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(region.usage());
        let view = view.push_next(&mut usage);
        let image = vk::ImageDescriptorInfoEXT::default()
            .view(&view)
            .layout(vk::ImageLayout::GENERAL);
        let data = vk::ResourceDescriptorDataEXT {
            p_image: &raw const image,
        };
        self.write(region.descriptor(), data, place)
    }

    fn write(
        &self,
        kind: vk::DescriptorType,
        data: vk::ResourceDescriptorDataEXT<'_>,
        place: vk::HostAddressRangeEXT<'_>,
    ) -> Result<()> {
        let resource = vk::ResourceDescriptorInfoEXT::default().ty(kind).data(data);
        unsafe {
            self.device
                .write_resource_descriptors(&[resource], &[place])?;
        }
        Ok(())
    }
}

fn mappings(
    image_stride: u64,
    sampler_stride: u64,
    placed_offset: u64,
) -> Vec<vk::DescriptorSetAndBindingMappingEXT<'static>> {
    let mapping = |set: u32, binding: u32| {
        vk::DescriptorSetAndBindingMappingEXT::default()
            .descriptor_set(set)
            .first_binding(binding)
            .binding_count(1)
            .resource_mask(vk::SpirvResourceTypeFlagsEXT::ALL)
    };
    let constant = |set: u32, binding: u32, offset: u64, stride: u64| {
        mapping(set, binding)
            .source(vk::DescriptorMappingSourceEXT::HEAP_WITH_CONSTANT_OFFSET)
            .source_data(vk::DescriptorMappingSourceDataEXT {
                constant_offset: vk::DescriptorMappingSourceConstantOffsetEXT::default()
                    .heap_offset(offset as u32)
                    .heap_array_stride(stride as u32),
            })
    };
    let images = Region::ALL.into_iter().map(|region| {
        let (set, binding) = region.binding();
        let offset = u64::from(region.first()) * image_stride;
        constant(set, binding, offset, image_stride)
    });
    let pushed = (0..PUSHED_BUFFERS).map(|binding| {
        mapping(PUSHED_SET, binding)
            .source(vk::DescriptorMappingSourceEXT::INDIRECT_ADDRESS)
            .source_data(vk::DescriptorMappingSourceDataEXT {
                indirect_address: vk::DescriptorMappingSourceIndirectAddressEXT::default()
                    .push_offset(0)
                    .address_offset(binding * size_of::<vk::DeviceAddress>() as u32),
            })
    });
    images
        .chain([
            constant(TABLE_SET, SAMPLER_BINDING, 0, sampler_stride),
            constant(TABLE_SET, PLACED_BINDING, placed_offset, 0),
        ])
        .chain(pushed)
        .collect()
}

impl std::fmt::Debug for DescriptorHeap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DescriptorHeap").finish_non_exhaustive()
    }
}
