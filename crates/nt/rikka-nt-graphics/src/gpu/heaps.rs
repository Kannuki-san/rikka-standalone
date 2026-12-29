use std::ffi::c_void;
use std::sync::OnceLock;

use rikka_nt_shader::{RangeKind, Roots, Slot, Stage, sets};
use rikka_sync::Mutex;
use rikka_vulkan::vk;
use rikka_vulkan_memory::Placement;
use rustc_hash::FxHashMap;

use super::copies::range;
use super::descriptors::kind_of;
use super::ring::LINE;
use super::{Buffer, Descriptor, Device, Error, Gpu, SamplerKey, Slice, put_descriptor};

type Properties = vk::PhysicalDeviceDescriptorHeapPropertiesEXT<'static>;
type Mapping = vk::DescriptorSetAndBindingMappingEXT<'static>;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HeapPlace {
    pub(crate) address: u64,
    pub(crate) reserve_offset: u64,
    pub(crate) reserve_len: u64,
    pub(crate) len: u64,
}

impl HeapPlace {
    pub(crate) fn of(block: &Buffer, reserve: u64) -> Self {
        Self {
            address: block.address,
            reserve_offset: 0,
            reserve_len: reserve,
            len: block.len,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Heap {
    Resources,
    Samplers,
}

pub(crate) struct Heaps {
    device: rikka_vulkan::Device,
    most_anisotropy: u32,
    properties: Properties,
    empty: [OnceLock<Option<Buffer>>; 2],
    nothing: OnceLock<[Descriptor; RESOURCE_KINDS.len()]>,
    borders: Mutex<FxHashMap<[u32; 4], u32>>,
    pub(crate) slots: SlotLayout,
    samplers: OnceLock<Option<SamplerHeap>>,
}

#[derive(Clone, Debug)]
pub(crate) struct SlotLayout {
    places: Vec<usize>,
    pub(crate) len: usize,
}

struct SamplerHeap {
    buffer: Buffer,
    known: Mutex<FxHashMap<SamplerKey, u32>>,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct StagePush {
    pub(crate) address: u64,
    pub(crate) block: u32,
}

const PUSH_LEN: usize = 256;
const STAGE_COUNT: usize = 6;
const STAGE_PUSH_AT: usize = PUSH_LEN - STAGE_COUNT * size_of::<StagePush>();

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeapRoom {
    pub(crate) place: HeapPlace,
    pub(crate) slice: Slice,
}

pub(crate) const LONG_TEXELS: usize = 4096;
const MOST_WITH_EMBEDDED: u64 = 2048;
const MOST_SAMPLERS: u64 = 4000;
pub(crate) const HEAD_LEN: u64 = 256;
const RESOURCE_KINDS: [vk::DescriptorType; 6] = [
    vk::DescriptorType::SAMPLED_IMAGE,
    vk::DescriptorType::STORAGE_IMAGE,
    vk::DescriptorType::UNIFORM_TEXEL_BUFFER,
    vk::DescriptorType::STORAGE_TEXEL_BUFFER,
    vk::DescriptorType::UNIFORM_BUFFER,
    vk::DescriptorType::STORAGE_BUFFER,
];

fn shape_of(properties: &Properties, kind: vk::DescriptorType) -> (u64, u64) {
    match kind {
        vk::DescriptorType::SAMPLER => (
            properties.sampler_descriptor_size,
            properties.sampler_descriptor_alignment,
        ),
        vk::DescriptorType::SAMPLED_IMAGE
        | vk::DescriptorType::STORAGE_IMAGE
        | vk::DescriptorType::UNIFORM_TEXEL_BUFFER
        | vk::DescriptorType::STORAGE_TEXEL_BUFFER => (
            properties.image_descriptor_size,
            properties.image_descriptor_alignment,
        ),
        _ => (
            properties.buffer_descriptor_size,
            properties.buffer_descriptor_alignment,
        ),
    }
}

impl SlotLayout {
    fn of(properties: &Properties) -> Self {
        let mut len = 0;
        let places = Slot::all().map(|slot| {
            let (room, alignment) = match slot {
                Slot::Sampler(_) => (size_of::<u32>(), align_of::<u32>()),
                _ => {
                    let (room, alignment) = shape_of(properties, kind_of(slot));
                    (room as usize, alignment as usize)
                }
            };
            let at = len_after(len, alignment);
            len = at + room;
            at
        });
        Self {
            places: places.collect(),
            len,
        }
    }

    pub(crate) fn at(&self, slot: Slot) -> usize {
        self.places[slot.binding() as usize]
    }

    pub(crate) fn name(&self) -> String {
        format!("heaps {:?} {}", self.places, self.len)
    }
}

pub(crate) fn bytes_of<T: Copy>(values: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), size_of_val(values)) }
}

pub(crate) const fn halves(number: u64) -> [u32; 2] {
    [number as u32, (number >> 32) as u32]
}

fn len_after(len: usize, alignment: usize) -> usize {
    len.next_multiple_of(alignment.max(1))
}

fn properties_of(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> Properties {
    let mut told = Properties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut told);
    unsafe {
        instance.get_physical_device_properties2(physical, &mut properties);
    }
    told.p_next = std::ptr::null_mut();
    told
}

fn sampler_reserve(properties: &Properties, count: u64) -> u64 {
    if count > MOST_WITH_EMBEDDED {
        properties.min_sampler_heap_reserved_range
    } else {
        properties.min_sampler_heap_reserved_range_with_embedded
    }
}

impl Heaps {
    pub(super) fn missing_from(
        instance: &rikka_vulkan::Instance,
        physical: vk::PhysicalDevice,
    ) -> Option<&'static str> {
        const PUSHED: u64 = rikka_nt_shader::ROOT_WORDS as u64 * 4;
        let properties = properties_of(instance, physical);
        let has_room_for = |count: u64| {
            properties.sampler_descriptor_size * count + sampler_reserve(&properties, count)
                <= properties.max_sampler_heap_size
        };
        let has_room = has_room_for(MOST_WITH_EMBEDDED) && has_room_for(MOST_SAMPLERS);
        let is_short = Layout::of(&properties).step as usize <= Descriptor::LONGEST;
        let has_push = properties.max_push_data_size >= PUSHED.max(PUSH_LEN as u64);
        [
            (has_room, "room for 4000 samplers in a heap"),
            (is_short, "descriptors of 64 bytes"),
            (has_push, "256 bytes of push data"),
        ]
        .into_iter()
        .find_map(|(is_there, name)| (!is_there).then_some(name))
    }

    pub(super) fn new(gpu: &Gpu, device: &rikka_vulkan::Device) -> Self {
        let properties = properties_of(&gpu.instance, gpu.physical);
        tracing::debug!(?properties, "descriptor heaps");
        Self {
            device: device.clone(),
            most_anisotropy: gpu.most_anisotropy(),
            properties,
            slots: SlotLayout::of(&properties),
            empty: [const { OnceLock::new() }; 2],
            nothing: OnceLock::new(),
            borders: Mutex::default(),
            samplers: OnceLock::new(),
        }
    }

    pub(crate) fn layout(&self) -> Layout {
        Layout::of(&self.properties)
    }

    pub(crate) fn resource_reserve(&self) -> u64 {
        self.properties.min_resource_heap_reserved_range
    }

    pub(crate) fn sampler_reserve_beside(&self, count: usize) -> u64 {
        sampler_reserve(&self.properties, count as u64)
    }

    pub(crate) fn len_of(&self, kind: vk::DescriptorType) -> usize {
        shape_of(&self.properties, kind).0 as usize
    }

    fn describe(
        &self,
        kind: vk::DescriptorType,
        data: vk::ResourceDescriptorDataEXT<'_>,
    ) -> Descriptor {
        Descriptor::written(self.len_of(kind), |to| self.describe_in(kind, data, to))
    }

    pub(crate) fn write_range(
        &self,
        kind: vk::DescriptorType,
        address: u64,
        len: u64,
        to: &mut [u8],
    ) {
        let range = range(address, len);
        let data = vk::ResourceDescriptorDataEXT {
            p_address_range: &raw const range,
        };
        self.describe_in(kind, data, to);
    }

    fn describe_in(
        &self,
        kind: vk::DescriptorType,
        data: vk::ResourceDescriptorDataEXT<'_>,
        to: &mut [u8],
    ) {
        let resources = [vk::ResourceDescriptorInfoEXT::default().ty(kind).data(data)];
        let to = [vk::HostAddressRangeEXT::default().address(to)];
        if let Err(error) = unsafe { self.device.write_resource_descriptors(&resources, &to) } {
            tracing::error!(?kind, "failed to write descriptor: {error}");
        }
    }

    pub(crate) fn nothing(&self, kind: vk::DescriptorType) -> &Descriptor {
        let all = self.nothing.get_or_init(|| {
            RESOURCE_KINDS.map(|kind| self.describe(kind, vk::ResourceDescriptorDataEXT::default()))
        });
        let index = RESOURCE_KINDS.iter().position(|known| *known == kind);
        &all[index.unwrap_or(RESOURCE_KINDS.len() - 1)]
    }

    pub(crate) fn buffer(
        &self,
        kind: vk::DescriptorType,
        address: u64,
        len: u64,
        format: vk::Format,
    ) -> Descriptor {
        if address == 0 || len == 0 {
            return *self.nothing(kind);
        }
        let range = range(address, len);
        let texels = vk::TexelBufferDescriptorInfoEXT::default()
            .format(format)
            .address_range(range);
        let is_typed = matches!(
            kind,
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER
        );
        let data = if is_typed {
            vk::ResourceDescriptorDataEXT {
                p_texel_buffer: &raw const texels,
            }
        } else {
            vk::ResourceDescriptorDataEXT {
                p_address_range: &raw const range,
            }
        };
        self.describe(kind, data)
    }

    pub(crate) fn image(
        &self,
        kind: vk::DescriptorType,
        view: &vk::ImageViewCreateInfo<'_>,
    ) -> Descriptor {
        let seen = vk::ImageDescriptorInfoEXT::default()
            .view(view)
            .layout(vk::ImageLayout::GENERAL);
        let data = vk::ResourceDescriptorDataEXT {
            p_image: &raw const seen,
        };
        self.describe(kind, data)
    }

    pub(crate) fn bind(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        heap: Heap,
        place: Option<HeapPlace>,
    ) {
        let Some(place) = place.or_else(|| self.empty(device, heap)) else {
            return;
        };
        let range = range(place.address, place.len);
        let request = vk::BindHeapInfoEXT::default()
            .heap_range(range)
            .reserved_range_offset(place.reserve_offset)
            .reserved_range_size(place.reserve_len);
        match heap {
            Heap::Resources => unsafe { self.device.cmd_bind_resource_heap(commands, &request) },
            Heap::Samplers => unsafe { self.device.cmd_bind_sampler_heap(commands, &request) },
        }
    }

    fn empty(&self, device: &Device, heap: Heap) -> Option<HeapPlace> {
        let len = match heap {
            Heap::Resources => self.properties.min_resource_heap_reserved_range,
            Heap::Samplers => sampler_reserve(&self.properties, 0),
        };
        let made = self.empty[heap as usize].get_or_init(|| {
            Buffer::new(device, len, Self::usage(), Placement::Device)
                .inspect_err(|error| tracing::error!("failed to make empty heap: {error}"))
                .ok()
        });
        let buffer = made.as_ref()?;
        Some(HeapPlace::of(buffer, len))
    }

    pub(crate) fn bind_slots(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        block: HeapPlace,
    ) {
        self.bind(device, commands, Heap::Resources, Some(block));
        let samplers = self.sampler_heap(device).map(|heap| HeapPlace {
            address: heap.buffer.address,
            reserve_offset: self.samplers_len(),
            reserve_len: sampler_reserve(&self.properties, MOST_SAMPLERS),
            len: heap.buffer.len,
        });
        self.bind(device, commands, Heap::Samplers, samplers);
    }

    pub(crate) fn push_stage(&self, commands: vk::CommandBuffer, stage: Stage, push: StagePush) {
        let first = (STAGE_PUSH_AT + stage as usize * size_of::<StagePush>()) / size_of::<u32>();
        let [low, high] = halves(push.address);
        self.push(commands, first, &[low, high, push.block]);
    }

    fn samplers_len(&self) -> u64 {
        (self.properties.sampler_descriptor_size * MOST_SAMPLERS).next_multiple_of(HEAD_LEN)
    }

    fn sampler_heap(&self, device: &Device) -> Option<&SamplerHeap> {
        let make = || -> Result<SamplerHeap, Error> {
            let reserve = sampler_reserve(&self.properties, MOST_SAMPLERS);
            let len = self.samplers_len() + reserve;
            let buffer = Buffer::new(device, len, Self::usage(), Placement::Upload)?;
            let heap = SamplerHeap {
                buffer,
                known: Mutex::default(),
            };
            self.sampler_index_in(&heap, &SamplerKey::default())?;
            Ok(heap)
        };
        let made = self.samplers.get_or_init(|| {
            make()
                .inspect_err(|error| tracing::error!("failed to make sampler heap: {error}"))
                .ok()
        });
        made.as_ref()
    }

    pub(crate) fn sampler_index(
        &self,
        device: &Device,
        sampler: &SamplerKey,
    ) -> Result<u32, Error> {
        let heap = self.sampler_heap(device).ok_or(Error::NoGpu)?;
        self.sampler_index_in(heap, sampler)
    }

    fn sampler_index_in(&self, heap: &SamplerHeap, sampler: &SamplerKey) -> Result<u32, Error> {
        const FULL: Error = Error::Call(vk::Result::ERROR_TOO_MANY_OBJECTS);
        let mapped = heap.buffer.mapped.ok_or(Error::NoGpu)?;
        let mut known = heap.known.lock();
        if let Some(index) = known.get(sampler) {
            return Ok(*index);
        }
        let index = known.len() as u64;
        if index == MOST_SAMPLERS {
            return Err(FULL);
        }
        let descriptor = self.sampler(sampler)?;
        let at = mapped + index * self.properties.sampler_descriptor_size;
        unsafe { put_descriptor(descriptor.bytes(), at as *mut u8) };
        known.insert(*sampler, index as u32);
        Ok(index as u32)
    }

    pub(crate) fn len_of_images(&self, count: usize) -> u64 {
        self.layout().step * count as u64
    }

    pub(crate) fn show(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        room: &HeapRoom,
        images: &[vk::ImageViewCreateInfo<'_>],
    ) -> u32 {
        let step = self.layout().step;
        for (index, image) in images.iter().enumerate() {
            let mut only =
                vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::SAMPLED);
            let view = image.push_next(&mut only);
            let descriptor = self.image(vk::DescriptorType::SAMPLED_IMAGE, &view);
            let at = room.slice.mapped as usize + index * step as usize;
            unsafe { put_descriptor(descriptor.bytes(), at as *mut u8) };
        }
        self.bind(device, commands, Heap::Resources, Some(room.place));
        self.bind(device, commands, Heap::Samplers, None);
        (room.slice.offset / step) as u32
    }

    pub(crate) fn usage() -> vk::BufferUsageFlags2 {
        vk::BufferUsageFlags2::DESCRIPTOR_HEAP_EXT | vk::BufferUsageFlags2::STORAGE_BUFFER
    }

    pub(crate) fn push_all<T: Copy>(&self, commands: vk::CommandBuffer, value: &T) {
        const { assert!(size_of::<T>().is_multiple_of(size_of::<u32>())) };
        self.push_bytes(commands, 0, bytes_of(std::slice::from_ref(value)));
    }

    pub(crate) fn push(&self, commands: vk::CommandBuffer, first: usize, words: &[u32]) {
        self.push_bytes(commands, first, bytes_of(words));
    }

    fn push_bytes(&self, commands: vk::CommandBuffer, first: usize, bytes: &[u8]) {
        let data = vk::HostAddressRangeConstEXT::default().address(bytes);
        let request = vk::PushDataInfoEXT::default()
            .offset(size_of::<u32>() as u32 * first as u32)
            .data(data);
        unsafe { self.device.cmd_push_data(commands, &request) };
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) notes: u64,
    pub(crate) long_texels: u64,
    pub(crate) resources: u64,
    pub(crate) step: u64,
}

impl Layout {
    fn of(properties: &Properties) -> Self {
        let step = properties
            .image_descriptor_size
            .max(properties.buffer_descriptor_size)
            .next_multiple_of(
                properties
                    .image_descriptor_alignment
                    .max(properties.buffer_descriptor_alignment)
                    .max(1),
            );
        let notes = properties
            .min_resource_heap_reserved_range
            .next_multiple_of(HEAD_LEN);
        let long_texels = (notes + HEAD_LEN).next_multiple_of(step.max(1));
        Self {
            notes,
            long_texels,
            resources: long_texels + step * LONG_TEXELS as u64,
            step,
        }
    }
}

struct Border {
    color: vk::SamplerCustomBorderColorCreateInfoEXT<'static>,
    index: vk::SamplerCustomBorderColorIndexCreateInfoEXT<'static>,
}

struct Embedded {
    information: vk::SamplerCreateInfo<'static>,
    reduction: Option<vk::SamplerReductionModeCreateInfo<'static>>,
    border: Option<Border>,
}

impl Embedded {
    fn link(&mut self) {
        let mut first: *const c_void = std::ptr::null();
        if let Some(reduction) = &self.reduction {
            first = std::ptr::from_ref(reduction).cast();
        }
        if let Some(Border { color, index }) = &mut self.border {
            index.p_next = first;
            color.p_next = std::ptr::from_ref(index).cast();
            first = std::ptr::from_ref(color).cast();
        }
        self.information.p_next = first;
    }

    fn mapping(&mut self, set: u32, binding: u32) -> Mapping {
        self.link();
        let source = vk::DescriptorMappingSourceConstantOffsetEXT {
            p_embedded_sampler: &raw const self.information,
            ..Default::default()
        };
        at_constant_offset(set, binding, source)
    }
}

#[derive(Default)]
pub(crate) struct Mappings {
    all: Vec<Mapping>,
    _embedded: Box<[Embedded]>,
}

unsafe impl Send for Mappings {}
unsafe impl Sync for Mappings {}

impl std::fmt::Debug for Mappings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut shown = formatter.debug_struct("Mappings");
        shown
            .field("count", &self.all.len())
            .finish_non_exhaustive()
    }
}

fn mapping(
    set: u32,
    first: u32,
    source: vk::DescriptorMappingSourceEXT,
    data: vk::DescriptorMappingSourceDataEXT<'static>,
) -> Mapping {
    vk::DescriptorSetAndBindingMappingEXT::default()
        .descriptor_set(set)
        .first_binding(first)
        .binding_count(1)
        .resource_mask(vk::SpirvResourceTypeFlagsEXT::ALL)
        .source(source)
        .source_data(data)
}

fn at_constant_offset(
    set: u32,
    first: u32,
    constant_offset: vk::DescriptorMappingSourceConstantOffsetEXT<'static>,
) -> Mapping {
    let data = vk::DescriptorMappingSourceDataEXT { constant_offset };
    let source = vk::DescriptorMappingSourceEXT::HEAP_WITH_CONSTANT_OFFSET;
    mapping(set, first, source, data)
}

impl Mappings {
    pub(crate) fn list(&self) -> vk::ShaderDescriptorSetAndBindingMappingInfoEXT<'_> {
        vk::ShaderDescriptorSetAndBindingMappingInfoEXT::default().mappings(&self.all)
    }
}

impl Heaps {
    pub(crate) fn stage_mappings(
        &self,
        stage: Stage,
        slots: impl IntoIterator<Item = Slot>,
    ) -> Mappings {
        let push_at = STAGE_PUSH_AT + stage as usize * size_of::<StagePush>();
        let address_at = (push_at + std::mem::offset_of!(StagePush, address)) as u32;
        let block_at = (push_at + std::mem::offset_of!(StagePush, block)) as u32;
        let all = slots.into_iter().map(|slot| {
            let at = self.slots.at(slot) as u32;
            let (source, data) = if let Slot::Sampler(_) = slot {
                let indirect_index = vk::DescriptorMappingSourceIndirectIndexEXT::default()
                    .push_offset(address_at)
                    .address_offset(at)
                    .heap_index_stride(self.properties.sampler_descriptor_size as u32);
                (
                    vk::DescriptorMappingSourceEXT::HEAP_WITH_INDIRECT_INDEX,
                    vk::DescriptorMappingSourceDataEXT { indirect_index },
                )
            } else {
                let push_index = vk::DescriptorMappingSourcePushIndexEXT::default()
                    .heap_offset(at)
                    .push_offset(block_at)
                    .heap_index_stride(LINE as u32);
                (
                    vk::DescriptorMappingSourceEXT::HEAP_WITH_PUSH_INDEX,
                    vk::DescriptorMappingSourceDataEXT { push_index },
                )
            };
            mapping(stage.set(), slot.binding(), source, data)
        });
        Mappings {
            all: all.collect(),
            _embedded: Box::default(),
        }
    }

    pub(crate) fn image_mappings(
        &self,
        samplers: &[(u32, SamplerKey)],
        images: u32,
        push_at: usize,
    ) -> Result<Mappings, Error> {
        let step = self.layout().step as u32;
        let push_index = vk::DescriptorMappingSourcePushIndexEXT::default()
            .push_offset(push_at as u32)
            .heap_index_stride(step)
            .heap_array_stride(step);
        let data = vk::DescriptorMappingSourceDataEXT { push_index };
        let source = vk::DescriptorMappingSourceEXT::HEAP_WITH_PUSH_INDEX;
        let mut all = vec![mapping(0, images, source, data)];
        let embedded = { samplers.iter() }.map(|(_, sampler)| self.embedded(sampler));
        let mut embedded = embedded.collect::<Result<Box<[_]>, _>>()?;
        for ((binding, _), made) in samplers.iter().zip(&mut embedded) {
            all.push(made.mapping(0, *binding));
        }
        Ok(Mappings {
            all,
            _embedded: embedded,
        })
    }

    pub(crate) fn mappings<'r>(
        &self,
        samplers: &[SamplerKey],
        roots: impl IntoIterator<Item = &'r Roots>,
    ) -> Result<Mappings, Error> {
        const WORD_LEN: u32 = 4;
        let layout = self.layout();
        let array = |set: u32, offset: u64, step: u64| {
            let source = vk::DescriptorMappingSourceConstantOffsetEXT::default()
                .heap_offset(offset as u32)
                .heap_array_stride(step as u32);
            at_constant_offset(set, 0, source)
        };
        let mut all = vec![
            array(sets::RESOURCES, layout.resources, layout.step),
            array(sets::SAMPLERS, 0, self.properties.sampler_descriptor_size),
            array(sets::NOTES, layout.notes, 0),
            array(sets::LONG_TEXELS, layout.long_texels, layout.step),
        ];
        let embedded = { samplers.iter() }.map(|sampler| self.embedded(sampler));
        let mut embedded = embedded.collect::<Result<Box<[_]>, _>>()?;
        for (binding, made) in (0..).zip(&mut embedded) {
            all.push(made.mapping(sets::FIXED_SAMPLERS, binding));
        }
        let mut words: Vec<u32> = { roots.into_iter() }
            .flat_map(|roots| &roots.views)
            .filter(|view| view.kind == RangeKind::Constants)
            .map(|view| view.at)
            .collect();
        words.sort_unstable();
        words.dedup();
        all.extend(words.into_iter().map(|at| {
            let data = vk::DescriptorMappingSourceDataEXT {
                push_address_offset: at * WORD_LEN,
            };
            let source = vk::DescriptorMappingSourceEXT::PUSH_ADDRESS;
            mapping(sets::ROOT_CONSTANTS, at, source, data)
        }));
        Ok(Mappings {
            all,
            _embedded: embedded,
        })
    }

    fn embedded(&self, sampler: &SamplerKey) -> Result<Embedded, Error> {
        let custom = sampler.custom_border();
        let border = custom.map(|color| self.border(sampler.border, color));
        let reduction = sampler
            .reduction()
            .map(|mode| vk::SamplerReductionModeCreateInfo::default().reduction_mode(mode));
        Ok(Embedded {
            information: sampler.information(self.most_anisotropy),
            reduction,
            border: border.transpose()?,
        })
    }

    fn border(&self, bits: [u32; 4], color: vk::ClearColorValue) -> Result<Border, Error> {
        let color = vk::SamplerCustomBorderColorCreateInfoEXT::default().custom_border_color(color);
        let mut borders = self.borders.lock();
        let index = if let Some(known) = borders.get(&bits) {
            *known
        } else {
            let index = unsafe { self.device.register_custom_border_color(&color, false)? };
            borders.insert(bits, index);
            index
        };
        Ok(Border {
            color,
            index: vk::SamplerCustomBorderColorIndexCreateInfoEXT::default().index(index),
        })
    }

    pub(crate) fn sampler(&self, sampler: &SamplerKey) -> Result<Descriptor, Error> {
        let mut made = self.embedded(sampler)?;
        made.link();
        let mut written = Ok(());
        let descriptor = Descriptor::written(self.len_of(vk::DescriptorType::SAMPLER), |bytes| {
            let to = [vk::HostAddressRangeEXT::default().address(bytes)];
            written = unsafe {
                self.device
                    .write_sampler_descriptors(&[made.information], &to)
            };
        });
        written?;
        Ok(descriptor)
    }
}
