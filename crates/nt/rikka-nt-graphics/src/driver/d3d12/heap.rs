use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_kernel::subsystem::{User, map_section, unmap_section};
use rikka_sync::Mutex;

use super::device::{DeviceState, Owner};
use super::feedback::Feedback;
use super::tiles::{TILE_LEN, Tiling};
use super::view::Views;
use super::{addresses, fresh, rays};
use crate::allocation::{self, ProgramMemory};
use crate::driver::result;
use crate::driver::sharing::Description;
use crate::driver::slot::Slot;
use crate::gpu::{Buffer, Device, Error, Format, Image, Layout, Plane};
use crate::kmt::structures;
use crate::shared::SharedMemory;

structures! {
    CreateHeap {
        len: u64,
        alignment: u64,
        pool: u32,
        page: u32,
        flags: u32,
        creation_mask: u32,
        visible_mask: u32,
        end: u32,
    }
    CreateResource {
        placed_in: u64,
        placed_at: u64,
        kind: u32,
        padding: u32,
        width: u64,
        height: u32,
        depth_or_layers: u16,
        level_count: u16,
        format: u32,
        samples: u32,
        sample_quality: u32,
        layout: u32,
        flags: u32,
        initial_layout: u32,
        row_major: u64,
        feedback_region: [u32; 3],
        castable_count: u32,
        castable: u64,
        address: u64,
    }
    AllocationInformation {
        len: u64,
        header_len: u64,
        additional_len: u64,
        alignment: u32,
        header_alignment: u32,
        additional_alignment: u32,
        layout: u32,
        transitions: [u8; 8],
    }
    PartInformation {
        offset: u64,
        row_len: u64,
        slice_len: u64,
        swizzles: [u16; 4],
    }
    OpenHeap {
        count: u32,
        padding: u32,
        allocations: u64,
        resource: u32,
        more_padding: u32,
        driver_data: u64,
        driver_data_len: u32,
        initial_state: u32,
    }
    Sizes {
        heap: u64,
        resource: u64,
    }
}

mod kind {
    pub(super) const BUFFER: u32 = 1;
    pub(super) const LINE: u32 = 2;
    pub(super) const PLANE: u32 = 3;
    pub(super) const SPACE: u32 = 4;
}

mod flag {
    pub(super) const RENDER_TARGET: u32 = 0x1;
    pub(super) const DEPTH: u32 = 0x2;
    pub(super) const SHADER_RESOURCE: u32 = 0x10;
    pub(super) const UNORDERED: u32 = 0x80;
}

const BUFFER_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(
    vk::BufferUsageFlags::TRANSFER_SRC.as_raw()
        | vk::BufferUsageFlags::TRANSFER_DST.as_raw()
        | vk::BufferUsageFlags::UNIFORM_BUFFER.as_raw()
        | vk::BufferUsageFlags::STORAGE_BUFFER.as_raw()
        | vk::BufferUsageFlags::UNIFORM_TEXEL_BUFFER.as_raw()
        | vk::BufferUsageFlags::STORAGE_TEXEL_BUFFER.as_raw()
        | vk::BufferUsageFlags::VERTEX_BUFFER.as_raw()
        | vk::BufferUsageFlags::INDEX_BUFFER.as_raw()
        | vk::BufferUsageFlags::INDIRECT_BUFFER.as_raw()
        | vk::BufferUsageFlags::CONDITIONAL_RENDERING_EXT.as_raw()
        | vk::BufferUsageFlags::TRANSFORM_FEEDBACK_BUFFER_EXT.as_raw()
        | vk::BufferUsageFlags::TRANSFORM_FEEDBACK_COUNTER_BUFFER_EXT.as_raw(),
);

fn buffer_usage(device: &Device) -> vk::BufferUsageFlags {
    if device.rays.is_none() {
        return BUFFER_USAGE;
    }
    BUFFER_USAGE
        | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
        | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
        | vk::BufferUsageFlags::SHADER_BINDING_TABLE_KHR
}

#[derive(Debug)]
pub(super) struct Heap {
    pub(super) buffer: Option<Buffer>,
    alone: vk::DeviceMemory,
    runtime: u64,
    is_shared: bool,
    view: Option<u64>,
}

#[derive(Debug)]
pub(super) struct Texture {
    pub(super) image: vk::Image,
    pub(super) views: Views,
    pub(super) format: Format,
    pub(super) number: u32,
    pub(super) extent: vk::Extent3D,
    pub(super) level_count: u32,
    pub(super) layer_count: u32,
    pub(super) samples: vk::SampleCountFlags,
    pub(super) kind: vk::ImageType,
    pub(super) feedback: Option<Feedback>,
    pub(super) is_target: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Bytes {
    pub(super) buffer: vk::Buffer,
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) address: u64,
    pub(super) mapped: Option<u64>,
}

#[derive(Debug)]
pub(super) enum Contained {
    Bytes(Bytes),
    Texture(Texture),
}

#[derive(Debug)]
pub(super) struct Resource {
    pub(super) contained: Contained,
    memory: vk::DeviceMemory,
    memory_offset: u64,
    is_shared: bool,
    pub(super) tiling: Option<Tiling>,
    pub(super) number: u32,
}

const ALLOCATION_STEP: u32 = 0x40;
static NEXT_NUMBER: AtomicU32 = AtomicU32::new(0x9000_0000);
static KNOWN: Mutex<Option<HashMap<u32, &'static Resource>>> = Mutex::new(None);

impl Heap {
    fn new(
        device: &Device,
        asked: &CreateHeap,
        runtime: u64,
        shared: Option<&SharedMemory>,
    ) -> Result<Self, Error> {
        let buffer = match shared {
            Some(shared) => {
                let len = asked.len.next_multiple_of(TILE_LEN);
                let (buffer, backing) = Buffer::exported(device, len, buffer_usage(device), false)?;
                shared.provide(backing, None);
                buffer
            }
            None => Self::allocate(device, asked)?,
        };
        Ok(Self::over(buffer, runtime, shared.is_some()))
    }

    fn over(buffer: Buffer, runtime: u64, is_shared: bool) -> Self {
        addresses::add(buffer.address, buffer.len, buffer.raw);
        Self {
            buffer: Some(buffer),
            alone: vk::DeviceMemory::null(),
            runtime,
            is_shared,
            view: None,
        }
    }

    fn over_program(device: &Device, memory: ProgramMemory, runtime: u64) -> Result<Self, Error> {
        let view = if memory.is_section == 0 {
            None
        } else {
            Some(map_section(Handle(memory.memory))?)
        };
        let address = view.unwrap_or(memory.memory);
        let buffer = Buffer::over_program(device, address, memory.len, buffer_usage(device))
            .inspect_err(|_| {
                let _ = view.map(unmap_section);
            })?;
        Ok(Self {
            view,
            ..Self::over(buffer, runtime, false)
        })
    }

    fn destroy(self, device: &Device) {
        if let Some(buffer) = self.buffer {
            rays::forget(device, buffer.address, buffer.len);
            addresses::remove(buffer.address);
            buffer.destroy(device);
        }
        unsafe { device.raw.free_memory(self.alone, None) };
        if let Some(Err(status)) = self.view.map(unmap_section) {
            tracing::warn!(%status, "failed to unmap memory of a program");
        }
    }

    fn allocate(device: &Device, asked: &CreateHeap) -> Result<Buffer, Error> {
        const SYSTEM_POOL: u32 = 0;
        const NOT_MAPPED: u32 = 0;
        const WRITE_BACK: u32 = 2;
        let location = match (asked.pool, asked.page) {
            (_, NOT_MAPPED) => MemoryLocation::GpuOnly,
            (_, WRITE_BACK) => MemoryLocation::GpuToCpu,
            (SYSTEM_POOL, _) => MemoryLocation::CpuToGpu,
            _ => MemoryLocation::CpuToGpu,
        };
        let alignment = asked.alignment.max(TILE_LEN);
        Buffer::aligned(device, asked.len, buffer_usage(device), location, alignment)
    }
}

impl Resource {
    pub(super) fn bytes(&self) -> Option<&Bytes> {
        match &self.contained {
            Contained::Bytes(bytes) => Some(bytes),
            Contained::Texture(_) => None,
        }
    }

    pub(super) fn texture(&self) -> Option<&Texture> {
        match &self.contained {
            Contained::Texture(texture) => Some(texture),
            Contained::Bytes(_) => None,
        }
    }

    pub(super) fn by_number(number: u32) -> Option<&'static Self> {
        KNOWN.lock().as_ref()?.get(&number).copied()
    }

    fn new(
        device: &Device,
        asked: &CreateResource,
        (memory, buffer): (Place, Bytes),
    ) -> Result<Self, Error> {
        let contained = if asked.kind == kind::BUFFER {
            Contained::Bytes(Bytes {
                len: asked.width,
                ..buffer
            })
        } else {
            let texture = Texture::new(device, asked, memory.sort())?;
            unsafe {
                device
                    .raw
                    .bind_image_memory(texture.image, memory.memory, memory.offset)
                    .inspect_err(|_| device.raw.destroy_image(texture.image, None))?;
            }
            Contained::Texture(texture)
        };
        Ok(Self::with(contained, memory))
    }

    fn with(contained: Contained, memory: Place) -> Self {
        Self {
            contained,
            memory: memory.memory,
            memory_offset: memory.offset,
            is_shared: memory.is_shared,
            tiling: None,
            number: NEXT_NUMBER.fetch_add(ALLOCATION_STEP, Ordering::Relaxed),
        }
    }

    fn reserved(device: &Device, asked: &CreateResource) -> Result<Self, Error> {
        let (contained, tiling) = if asked.kind == kind::BUFFER {
            let len = asked.width.next_multiple_of(TILE_LEN);
            let buffer = reserved_buffer(device, len)?;
            let at = vk::BufferDeviceAddressInfo::default().buffer(buffer);
            let address = unsafe { device.raw.get_buffer_device_address(&at) };
            addresses::add(address, len, buffer);
            let bytes = Bytes {
                buffer,
                offset: 0,
                len: asked.width,
                address,
                mapped: None,
            };
            (Contained::Bytes(bytes), Tiling::of_buffer(buffer, len))
        } else {
            let texture = Texture::new(device, asked, Sort::Reserved)?;
            let tiling = Tiling::of_texture(device, &texture)
                .inspect_err(|_| unsafe { device.raw.destroy_image(texture.image, None) })?;
            (Contained::Texture(texture), tiling)
        };
        Ok(Self {
            contained,
            memory: vk::DeviceMemory::null(),
            memory_offset: 0,
            is_shared: false,
            tiling: Some(tiling),
            number: NEXT_NUMBER.fetch_add(ALLOCATION_STEP, Ordering::Relaxed),
        })
    }

    fn destroy(self, device: &Device) {
        if let Some(known) = KNOWN.lock().as_mut() {
            known.remove(&self.number);
        }
        super::descriptor::forget_long_texels(self.number);
        if let Contained::Texture(texture) = &self.contained {
            texture.views.destroy(device);
            unsafe { device.raw.destroy_image(texture.image, None) };
        } else if let (Contained::Bytes(bytes), Some(tiling)) = (&self.contained, &self.tiling) {
            addresses::remove(bytes.address);
            unsafe { device.raw.destroy_buffer(tiling.buffer, None) };
        }
    }
}

fn reserved_buffer(device: &Device, len: u64) -> Result<vk::Buffer, Error> {
    device.create_buffer(
        len,
        buffer_usage(device),
        vk::BufferCreateFlags::SPARSE_BINDING
            | vk::BufferCreateFlags::SPARSE_RESIDENCY
            | vk::BufferCreateFlags::SPARSE_ALIASED,
        vk::ExternalMemoryHandleTypeFlags::empty(),
    )
}

#[derive(Clone, Copy, Debug)]
struct Place {
    memory: vk::DeviceMemory,
    offset: u64,
    is_shared: bool,
}

impl Place {
    fn sort(self) -> Sort {
        if self.is_shared {
            Sort::Shared
        } else {
            Sort::Placed
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Placed,
    Shared,
    Reserved,
}

impl Texture {
    fn describe(
        asked: &CreateResource,
        sort: Sort,
        device: &Device,
    ) -> Result<(Self, vk::ImageCreateInfo<'static>), Error> {
        let is_depth = asked.flags & flag::DEPTH != 0;
        let [region_width, region_height, _] = asked.feedback_region;
        let feedback = Feedback::new(
            asked.format,
            [region_width, region_height],
            u32::from(asked.level_count).max(1),
        );
        let format = if feedback.is_some() {
            Feedback::format()
        } else if is_depth || Format::is_depth_only(asked.format) {
            device.gpu.depth_format(asked.format)
        } else {
            Format::color(asked.format)
        };
        let format = format.ok_or(Error::Call(vk::Result::ERROR_FORMAT_NOT_SUPPORTED))?;
        let kind = match asked.kind {
            kind::LINE => vk::ImageType::TYPE_1D,
            kind::SPACE => vk::ImageType::TYPE_3D,
            _ => vk::ImageType::TYPE_2D,
        };
        let is_space = kind == vk::ImageType::TYPE_3D;
        let count = u32::from(asked.depth_or_layers).max(1);
        let mut texture = Self {
            image: vk::Image::null(),
            views: Views::default(),
            format,
            number: asked.format,
            extent: vk::Extent3D {
                width: format.stored_width(asked.width as u32),
                height: asked.height.max(1),
                depth: if is_space { count } else { 1 },
            },
            level_count: u32::from(asked.level_count).max(1),
            layer_count: if is_space { 1 } else { count },
            samples: vk::SampleCountFlags::from_raw(asked.samples.max(1)),
            kind,
            feedback,
            is_target: false,
        };
        if let Some(feedback) = &feedback {
            texture.extent = feedback.map_extent(texture.extent);
            texture.level_count = 1;
        }
        let mut usage = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        for (bit, needed) in [
            (flag::RENDER_TARGET, vk::ImageUsageFlags::COLOR_ATTACHMENT),
            (flag::DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT),
            (flag::SHADER_RESOURCE, vk::ImageUsageFlags::SAMPLED),
            (flag::UNORDERED, vk::ImageUsageFlags::STORAGE),
        ] {
            if asked.flags & bit != 0 {
                usage |= needed;
            }
        }
        if device.rates.is_some() && format.raw == vk::Format::R8_UINT && texture.takes_rates(kind)
        {
            usage |= vk::ImageUsageFlags::FRAGMENT_SHADING_RATE_ATTACHMENT_KHR;
        }
        if feedback.is_some() {
            usage |= vk::ImageUsageFlags::STORAGE;
        }
        if crate::video::Format::from_number(asked.format).is_some_and(|format| format.is_yuv()) {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED;
        }
        if texture.samples != vk::SampleCountFlags::TYPE_1 {
            usage |= vk::ImageUsageFlags::SAMPLED;
        } else if feedback.is_none() && !is_depth && texture.takes_resolved(device) {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
        }
        texture.is_target = usage.intersects(
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        );
        let mut flags = if sort == Sort::Reserved {
            vk::ImageCreateFlags::SPARSE_BINDING
                | vk::ImageCreateFlags::SPARSE_RESIDENCY
                | vk::ImageCreateFlags::SPARSE_ALIASED
        } else {
            vk::ImageCreateFlags::ALIAS
        };
        if !is_depth {
            flags |= vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE;
        } else if texture.samples != vk::SampleCountFlags::TYPE_1 && device.positions.is_some() {
            flags |= vk::ImageCreateFlags::SAMPLE_LOCATIONS_COMPATIBLE_DEPTH_EXT;
        }
        let is_square = texture.extent.width == texture.extent.height;
        let is_plain = texture.samples == vk::SampleCountFlags::TYPE_1;
        if kind == vk::ImageType::TYPE_2D && texture.layer_count >= 6 && is_square && is_plain {
            flags |= vk::ImageCreateFlags::CUBE_COMPATIBLE;
        }
        if is_space && asked.flags & (flag::RENDER_TARGET | flag::UNORDERED) != 0 {
            flags |= vk::ImageCreateFlags::TYPE_2D_ARRAY_COMPATIBLE;
        }
        let information = vk::ImageCreateInfo::default()
            .flags(flags)
            .image_type(kind)
            .format(format.raw)
            .extent(texture.extent)
            .mip_levels(texture.level_count)
            .array_layers(texture.layer_count)
            .samples(texture.samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage);
        Ok((texture, information))
    }

    fn new(device: &Device, asked: &CreateResource, sort: Sort) -> Result<Self, Error> {
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        let (mut texture, mut information) = Self::describe(asked, sort, device)?;
        if sort == Sort::Shared {
            information = information.push_next(&mut external);
        }
        if device.families.len() > 1 {
            information = information
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&device.families);
        }
        texture.image = unsafe { device.raw.create_image(&information, None)? };
        Ok(texture)
    }

    fn takes_rates(&self, kind: vk::ImageType) -> bool {
        kind == vk::ImageType::TYPE_2D
            && self.samples == vk::SampleCountFlags::TYPE_1
            && self.level_count == 1
    }

    pub(super) fn level_extent(&self, level: u32) -> vk::Extent3D {
        vk::Extent3D {
            width: (self.extent.width >> level).max(1),
            height: (self.extent.height >> level).max(1),
            depth: (self.extent.depth >> level).max(1),
        }
    }

    pub(super) fn part(&self, subresource: u32) -> (vk::ImageAspectFlags, u32, u32) {
        let level = subresource % self.level_count;
        let layer = subresource / self.level_count % self.layer_count;
        let plane = subresource / self.level_count / self.layer_count;
        (self.aspect(plane), level, layer)
    }

    pub(super) fn aspect(&self, plane: u32) -> vk::ImageAspectFlags {
        let aspects = self.format.aspects();
        if let Some(part) = self.plane(plane) {
            part.aspect.unwrap_or(aspects)
        } else if !aspects.contains(vk::ImageAspectFlags::DEPTH) {
            aspects
        } else if plane == 0 {
            vk::ImageAspectFlags::DEPTH
        } else {
            vk::ImageAspectFlags::STENCIL
        }
    }

    fn takes_resolved(&self, device: &Device) -> bool {
        self.kind == vk::ImageType::TYPE_2D
            && self.level_count == 1
            && self.format.block == 1
            && device
                .gpu
                .features_of(self.format)
                .optimal_tiling_features
                .contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT)
    }

    pub(super) fn plane(&self, plane: u32) -> Option<Plane> {
        let is_apart = self.format.layout == Layout::Planes;
        is_apart.then(|| self.format.planes().get(plane as usize).copied())?
    }

    pub(super) fn plane_extent(&self, level: u32, plane: u32) -> vk::Extent3D {
        let extent = self.level_extent(level);
        self.plane(plane)
            .map_or(extent, |plane| plane.extent(extent))
    }

    pub(super) fn part_extent(&self, subresource: u32) -> vk::Extent3D {
        let level = subresource % self.level_count;
        self.plane_extent(level, subresource / self.level_count / self.layer_count)
    }

    pub(super) fn plane_count(&self) -> u32 {
        if self.format.layout == Layout::Planes {
            2
        } else {
            1
        }
    }

    pub(super) fn texels_across(&self) -> u32 {
        if self.format.layout == Layout::Pairs {
            2
        } else {
            1
        }
    }

    pub(super) fn whole(&self) -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange::default()
            .aspect_mask(self.format.aspects())
            .level_count(vk::REMAINING_MIP_LEVELS)
            .layer_count(vk::REMAINING_ARRAY_LAYERS)
    }
}

pub(super) fn sizes(to: User<Sizes>, _owner: Owner) -> u64 {
    let address = to.address();
    let _ = to.write(Sizes {
        heap: crate::driver::slot::SLOT_LEN,
        resource: crate::driver::slot::SLOT_LEN,
    });
    address
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    owner: Owner,
    heap: User<CreateHeap>,
    heap_slot: Slot<Heap>,
    runtime: u64,
    resource: User<CreateResource>,
    _clear: u64,
    _session: u64,
    resource_slot: Slot<Resource>,
) -> u32 {
    let Some(state) = owner.get() else {
        return result::made(Err(Error::NoGpu));
    };
    let is_placed = Cell::new(false);
    let made = || -> Result<(), Error> {
        let device = state.gpu;
        let mut is_blank = false;
        if let Some(asked) = heap.given() {
            let asked = asked.read()?;
            tracing::debug!(?asked, "heap");
            const NOT_ZEROED: u32 = 0x1000;
            let resource = resource.given().map(User::read).transpose()?;
            let description = resource.as_ref().map(describe).unwrap_or_default();
            let number = state.allocator.tell(&description, runtime)?;
            let shared = allocation::memory(number);
            let heap = Heap::new(device, &asked, runtime, shared.as_deref())
                .inspect_err(|_| state.allocator.forget(runtime))?;
            let is_hidden = heap
                .buffer
                .as_ref()
                .is_some_and(|buffer| buffer.mapped.is_none());
            is_blank = asked.flags & NOT_ZEROED == 0 && is_hidden;
            heap_slot.put(Some(Box::new(heap)))?;
            is_placed.set(true);
        }
        let Some(asked) = resource.given() else {
            if let Some(heap) = heap_slot.get().filter(|_| is_blank) {
                let (_, bytes) = place_in(heap)?;
                fresh::welcome_bytes(bytes);
            }
            return Ok(());
        };
        let asked = asked.read()?;
        tracing::debug!(?asked, "resource");
        let own = if heap.is_null() {
            None
        } else {
            heap_slot.get()
        };
        let made = if let Some(heap) = own {
            Resource::new(device, &asked, place_in(heap)?)?
        } else if asked.placed_in == 0 {
            Resource::reserved(device, &asked)?
        } else {
            use rikka_nt_kernel::subsystem::Argument as _;
            let base = Slot::<Resource>::from_raw(asked.placed_in).get();
            let base = base.ok_or(Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED))?;
            let bytes = base.bytes().ok_or(Error::NoGpu)?;
            let place = Place {
                memory: base.memory,
                offset: base.memory_offset + asked.placed_at,
                is_shared: base.is_shared,
            };
            let bytes = Bytes {
                offset: bytes.offset + asked.placed_at,
                address: bytes.address + asked.placed_at,
                mapped: bytes.mapped.map(|mapped| mapped + asked.placed_at),
                ..*bytes
            };
            Resource::new(device, &asked, (place, bytes))?
        };
        keep(resource_slot, made)?;
        if let Some(made) = resource_slot.get() {
            fresh::welcome(made, is_blank && !heap.is_null());
            if made.is_shared {
                fresh::finish(device)?;
            }
        }
        Ok(())
    };
    let made = made();
    if made.is_err()
        && is_placed.get()
        && let Some(heap) = heap_slot.take()
    {
        discard(state, *heap);
    }
    result::made(made)
}

fn discard(state: &DeviceState, heap: Heap) {
    if let Some(buffer) = &heap.buffer {
        fresh::forget_bytes(buffer.address);
    }
    state.allocator.forget(heap.runtime);
    heap.destroy(state.gpu);
}

fn keep(slot: Slot<Resource>, made: Resource) -> Result<(), NtStatus> {
    let number = made.number;
    slot.put(Some(Box::new(made)))?;
    if let Some(made) = slot.get() {
        KNOWN.lock().get_or_insert_default().insert(number, made);
    }
    Ok(())
}

fn place_in(heap: &Heap) -> Result<(Place, Bytes), Error> {
    let buffer = heap.buffer.as_ref().ok_or(Error::NoGpu)?;
    let (memory, offset) = buffer.memory().ok_or(Error::NoGpu)?;
    let is_shared = heap.is_shared;
    Ok((
        Place {
            memory,
            offset,
            is_shared,
        },
        Bytes {
            buffer: buffer.raw,
            offset: 0,
            len: buffer.len,
            address: buffer.address,
            mapped: buffer.mapped,
        },
    ))
}

pub(super) fn opened_sizes(to: User<Sizes>, owner: Owner) -> u64 {
    sizes(to, owner)
}

const BINDS: [(u32, u32); 4] = [
    (flag::RENDER_TARGET, bind::RENDER_TARGET),
    (flag::DEPTH, bind::DEPTH),
    (flag::SHADER_RESOURCE, bind::SHADER_RESOURCE),
    (flag::UNORDERED, bind::UNORDERED),
];

mod bind {
    pub(super) const SHADER_RESOURCE: u32 = 0x8;
    pub(super) const RENDER_TARGET: u32 = 0x20;
    pub(super) const DEPTH: u32 = 0x40;
    pub(super) const UNORDERED: u32 = 0x100;
}

fn describe(asked: &CreateResource) -> Description {
    const IS_SHARED: u32 = 0x2;
    let count = u32::from(asked.depth_or_layers).max(1);
    let is_space = asked.kind == kind::SPACE;
    let binds = BINDS.into_iter();
    Description {
        dimension: asked.kind,
        bind: binds
            .filter(|(flag, _)| asked.flags & flag != 0)
            .fold(0, |all, (_, bind)| all | bind),
        misc: IS_SHARED,
        format: asked.format,
        samples: asked.samples,
        sample_quality: asked.sample_quality,
        level_count: asked.level_count.into(),
        layer_count: if is_space { 1 } else { count },
        width: asked.width as u32,
        height: asked.height,
        depth: if is_space { count } else { 1 },
        ..Description::default()
    }
}

fn described(description: &Description) -> CreateResource {
    const CUBE: u32 = 5;
    let is_space = description.dimension == kind::SPACE;
    let count = if is_space {
        description.depth
    } else {
        description.layer_count
    };
    let binds = BINDS.into_iter();
    CreateResource {
        placed_in: 0,
        placed_at: 0,
        kind: if description.dimension == CUBE {
            kind::PLANE
        } else {
            description.dimension
        },
        padding: 0,
        width: description.width.into(),
        height: description.height,
        depth_or_layers: count as u16,
        level_count: description.level_count as u16,
        format: description.format,
        samples: description.samples,
        sample_quality: description.sample_quality,
        layout: layout::UNDEFINED,
        flags: binds
            .filter(|(_, bind)| description.bind & bind != 0)
            .fold(0, |all, (flag, _)| all | flag),
        initial_layout: 0,
        row_major: 0,
        feedback_region: [0; 3],
        castable_count: 0,
        castable: 0,
        address: 0,
    }
}

pub(super) fn open(
    owner: Owner,
    request: User<OpenHeap>,
    heap_slot: Slot<Heap>,
    runtime: u64,
    _session: u64,
    resource_slot: Slot<Resource>,
) -> u32 {
    let opened = || -> Result<(), Error> {
        let state = owner.get().ok_or(Error::NoGpu)?;
        let device = state.gpu;
        let given = request.read()?;
        if let Some(memory) = ProgramMemory::read(given.driver_data, given.driver_data_len) {
            let heap = Heap::over_program(device, memory, runtime)?;
            let (place, bytes) = place_in(&heap)?;
            heap_slot.put(Some(Box::new(heap)))?;
            if resource_slot.address() != 0 {
                let whole = Resource::with(Contained::Bytes(bytes), place);
                keep(resource_slot, whole)?;
            }
            return Ok(());
        }
        let description = Description::read(given.driver_data, given.driver_data_len)?;
        tracing::debug!(?description, "opened");
        let shared = allocation::memory(given.resource).ok_or(NtStatus::INVALID_HANDLE)?;
        let backing = shared.backing().ok_or(NtStatus::INVALID_HANDLE)?;
        let asked = described(&description);
        if backing.is_whole {
            let (mut texture, information) = Texture::describe(&asked, Sort::Shared, device)?;
            let image = Image::imported(device, &information, backing)?;
            texture.image = image.raw;
            heap_slot.put(Some(Box::new(Heap {
                buffer: None,
                alone: image.dedicated,
                runtime,
                is_shared: true,
                view: None,
            })))?;
            let place = Place {
                memory: image.dedicated,
                offset: 0,
                is_shared: true,
            };
            let opened = Resource::with(Contained::Texture(texture), place);
            return Ok(keep(resource_slot, opened)?);
        }
        let buffer = Buffer::imported(device, backing.len, buffer_usage(device), backing)?;
        heap_slot.put(Some(Box::new(Heap::over(buffer, runtime, true))))?;
        if let Some(heap) = heap_slot.get()
            && description.dimension != 0
        {
            keep(
                resource_slot,
                Resource::new(device, &asked, place_in(heap)?)?,
            )?;
        }
        Ok(())
    };
    result::made(opened())
}

pub(super) fn destroy(owner: Owner, heap: Slot<Heap>, resource: Slot<Resource>) {
    let Some(state) = owner.get() else {
        return;
    };
    if let Some(resource) = resource.take() {
        fresh::forget(&resource);
        resource.destroy(state.gpu);
    }
    if let Some(heap) = heap.take() {
        discard(state, *heap);
    }
}

mod layout {
    pub(super) const UNDEFINED: u32 = 0;
    pub(super) const ROW_MAJOR: u32 = 1;
}

impl AllocationInformation {
    fn of_buffer(len: u64) -> Self {
        const ALIGNMENT: u64 = 0x1_0000;
        Self::new(len, ALIGNMENT, layout::ROW_MAJOR)
    }

    fn of_texture(needed: vk::MemoryRequirements) -> Self {
        const ALIGNMENT: u64 = 0x1_0000;
        let alignment = needed.alignment.max(ALIGNMENT);
        Self::new(needed.size, alignment, layout::UNDEFINED)
    }

    fn new(len: u64, alignment: u64, layout: u32) -> Self {
        Self {
            len: len.next_multiple_of(alignment),
            header_len: 0,
            additional_len: 0,
            alignment: alignment as u32,
            header_alignment: 1,
            additional_alignment: 1,
            layout,
            transitions: [0; 8],
        }
    }
}

type MeasureKey = ([u32; 9], u64);

impl CreateResource {
    fn key(&self, alignment_limit: u32) -> MeasureKey {
        let [region_width, region_height, _] = self.feedback_region;
        let words = [
            self.kind,
            self.height,
            u32::from(self.depth_or_layers) << 16 | u32::from(self.level_count),
            self.format,
            self.samples,
            self.flags,
            region_width,
            region_height,
            alignment_limit,
        ];
        (words, self.width)
    }
}

const MOST_MEASURED: usize = 0x1000;
static MEASURED: Mutex<Option<HashMap<MeasureKey, AllocationInformation>>> = Mutex::new(None);

pub(super) fn allocation_information(
    owner: Owner,
    request: User<CreateResource>,
    _optimize: u32,
    alignment_limit: u32,
    _mask: u32,
    to: User<AllocationInformation>,
) {
    let Some(state) = owner.get() else {
        return;
    };
    let measure = || -> Result<AllocationInformation, Error> {
        let asked = request.read()?;
        if asked.kind == kind::BUFFER {
            return Ok(AllocationInformation::of_buffer(asked.width));
        }
        let key = asked.key(alignment_limit);
        if let Some(known) = MEASURED.lock().get_or_insert_default().get(&key) {
            return Ok(*known);
        }
        let (_, information) = Texture::describe(&asked, Sort::Placed, state.gpu)?;
        let question = vk::DeviceImageMemoryRequirements::default().create_info(&information);
        let mut answer = vk::MemoryRequirements2::default();
        unsafe {
            state
                .gpu
                .raw
                .get_device_image_memory_requirements(&question, &mut answer);
        }
        let mut needed = answer.memory_requirements;
        needed.alignment = needed.alignment.max(u64::from(alignment_limit));
        let measured = AllocationInformation::of_texture(needed);
        let mut known = MEASURED.lock();
        let known = known.get_or_insert_default();
        if known.len() == MOST_MEASURED {
            known.clear();
        }
        known.insert(key, measured);
        Ok(measured)
    };
    let answer = measure().unwrap_or_else(|error| {
        tracing::error!("failed to measure resource: {error}");
        AllocationInformation {
            len: u64::MAX,
            ..AllocationInformation::of_buffer(0)
        }
    });
    let _ = to.write(answer);
}

pub(super) fn existing_allocation_information(
    owner: Owner,
    resource: Slot<Resource>,
    to: User<AllocationInformation>,
) {
    let (Some(state), Some(resource)) = (owner.get(), resource.get()) else {
        return;
    };
    let _ = to.write(match &resource.contained {
        Contained::Bytes(bytes) => AllocationInformation::of_buffer(bytes.len),
        Contained::Texture(texture) => {
            let raw = &state.gpu.raw;
            let needed = unsafe { raw.get_image_memory_requirements(texture.image) };
            AllocationInformation::of_texture(needed)
        }
    });
}

pub(super) fn part_information(
    _owner: Owner,
    resource: Slot<Resource>,
    _part: u32,
    to: User<PartInformation>,
) {
    let len = resource
        .get()
        .and_then(Resource::bytes)
        .map_or(0, |bytes| bytes.len);
    let _ = to.write(PartInformation {
        offset: 0,
        row_len: len,
        slice_len: len,
        swizzles: [0; 4],
    });
}

pub(super) fn map(_owner: Owner, heap: Slot<Heap>, to: User<u64>) -> u32 {
    let mapped = heap.get().and_then(|heap| heap.buffer.as_ref()?.mapped);
    mapped.map_or(result::FAILED, |address| result::of(to.write(address)))
}

pub(super) fn unmap(_owner: Owner, _heap: Slot<Heap>) {}

pub(super) fn address(_owner: Owner, resource: Slot<Resource>) -> u64 {
    resource
        .get()
        .and_then(Resource::bytes)
        .map_or(0, |bytes| bytes.address)
}

pub(super) fn allocation_handle(_owner: Owner, resource: Slot<Resource>) -> u32 {
    resource.get().map_or(0, |resource| resource.number)
}

const _: () = assert!(size_of::<CreateResource>() == 104);
const _: () = assert!(size_of::<AllocationInformation>() == 48);
