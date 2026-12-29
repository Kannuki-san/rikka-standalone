use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use ash::vk;
use gpu_allocator::MemoryLocation;
use rikka_nt_shader::{RangeKind, Roots, sets};
use rikka_sync::Mutex;
use rustc_hash::FxHashMap;

use super::{Buffer, Descriptor, Device, Error, Gpu, SamplerKey};

pub(crate) const EXTENSION: &CStr = c"VK_EXT_descriptor_heap";
pub(super) const IN_HEAPS: u64 = 1 << 36;

const BUFFER_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(0x1000_0000);

mod kind {
    pub(super) const TEXELS: i32 = 1_000_135_000;
    pub(super) const IMAGE: i32 = 1_000_135_001;
    pub(super) const RESOURCE: i32 = 1_000_135_002;
    pub(super) const BIND: i32 = 1_000_135_003;
    pub(super) const PUSH: i32 = 1_000_135_004;
    pub(super) const MAPPING: i32 = 1_000_135_005;
    pub(super) const MAPPINGS: i32 = 1_000_135_006;
    pub(super) const PROPERTIES: i32 = 1_000_135_008;
    pub(super) const FEATURES: i32 = 1_000_135_009;
    pub(super) const BORDER: i32 = 1_000_135_011;
}

const fn named(kind: i32) -> vk::StructureType {
    vk::StructureType::from_raw(kind)
}

#[repr(C)]
pub(super) struct Features {
    kind: vk::StructureType,
    pub(super) next: *mut c_void,
    is_on: vk::Bool32,
    replays: vk::Bool32,
}

impl Features {
    pub(super) fn new() -> Self {
        Self {
            kind: named(kind::FEATURES),
            next: std::ptr::null_mut(),
            is_on: vk::TRUE,
            replays: vk::FALSE,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Properties {
    kind: vk::StructureType,
    next: usize,
    sampler_heap_alignment: u64,
    resource_heap_alignment: u64,
    longest_sampler_heap: u64,
    longest_resource_heap: u64,
    sampler_reserve: u64,
    sampler_reserve_with_embedded: u64,
    resource_reserve: u64,
    sampler_len: u64,
    image_len: u64,
    buffer_len: u64,
    sampler_alignment: u64,
    image_alignment: u64,
    buffer_alignment: u64,
    longest_push: u64,
    replay_len: usize,
    most_embedded: u32,
    conversion_count: u32,
    is_sparse: vk::Bool32,
    is_protected: vk::Bool32,
}

#[repr(C)]
struct HostRange {
    address: *mut c_void,
    len: usize,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct DeviceRange {
    address: u64,
    len: u64,
}

#[repr(C)]
struct Texels {
    kind: vk::StructureType,
    next: *const c_void,
    format: vk::Format,
    range: DeviceRange,
}

#[repr(C)]
struct SeenImage {
    kind: vk::StructureType,
    next: *const c_void,
    view: *const c_void,
    layout: vk::ImageLayout,
}

#[repr(C)]
struct Resource {
    kind: vk::StructureType,
    next: *const c_void,
    descriptor: vk::DescriptorType,
    data: *const c_void,
}

#[repr(C)]
struct Bind {
    kind: vk::StructureType,
    next: *const c_void,
    range: DeviceRange,
    reserve_offset: u64,
    reserve_len: u64,
}

#[repr(C)]
struct Push {
    kind: vk::StructureType,
    next: *const c_void,
    offset: u32,
    data: *const c_void,
    len: usize,
}

#[repr(C)]
struct BorderIndex {
    kind: vk::StructureType,
    next: *const c_void,
    index: u32,
}

const LONGEST_SOURCE: usize = 56;

#[derive(Clone, Copy)]
#[repr(C, align(8))]
struct Source([u8; LONGEST_SOURCE]);

#[derive(Clone, Copy)]
#[repr(C)]
struct ConstantOffset {
    offset: u32,
    step: u32,
    embedded: *const c_void,
    sampler_offset: u32,
    sampler_step: u32,
}

impl Source {
    fn of<T: Copy>(value: T) -> Self {
        const { assert!(size_of::<T>() <= LONGEST_SOURCE && align_of::<T>() <= 8) };
        let mut source = Self([0; LONGEST_SOURCE]);
        unsafe { source.0.as_mut_ptr().cast::<T>().write(value) };
        source
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Mapping {
    kind: vk::StructureType,
    next: *const c_void,
    set: u32,
    first: u32,
    count: u32,
    resources: u32,
    source: u32,
    data: Source,
}

#[repr(C)]
struct MappingList {
    kind: vk::StructureType,
    next: *const c_void,
    count: u32,
    mappings: *const Mapping,
}

const _: () = assert!(size_of::<Mapping>() == 96);
const _: () = assert!(size_of::<Properties>() == 152);

type WriteSamplers = unsafe extern "system" fn(
    vk::Device,
    u32,
    *const vk::SamplerCreateInfo<'_>,
    *const HostRange,
) -> vk::Result;
type WriteResources =
    unsafe extern "system" fn(vk::Device, u32, *const Resource, *const HostRange) -> vk::Result;
type BindHeap = unsafe extern "system" fn(vk::CommandBuffer, *const Bind);
type PushData = unsafe extern "system" fn(vk::CommandBuffer, *const Push);
type RegisterBorder = unsafe extern "system" fn(
    vk::Device,
    *const vk::SamplerCustomBorderColorCreateInfoEXT<'_>,
    vk::Bool32,
    *mut u32,
) -> vk::Result;

struct Functions {
    write_samplers: WriteSamplers,
    write_resources: WriteResources,
    bind_samplers: BindHeap,
    bind_resources: BindHeap,
    push: PushData,
    register_border: RegisterBorder,
}

impl Functions {
    fn load(instance: &ash::Instance, device: vk::Device) -> Option<Self> {
        let find = |name: &CStr| unsafe {
            (instance.fp_v1_0().get_device_proc_addr)(device, name.as_ptr())
        };
        macro_rules! function {
            ($name:literal as $kind:ty) => {
                unsafe { std::mem::transmute::<unsafe extern "system" fn(), $kind>(find($name)?) }
            };
        }
        Some(Self {
            write_samplers: function!(c"vkWriteSamplerDescriptorsEXT" as WriteSamplers),
            write_resources: function!(c"vkWriteResourceDescriptorsEXT" as WriteResources),
            bind_samplers: function!(c"vkCmdBindSamplerHeapEXT" as BindHeap),
            bind_resources: function!(c"vkCmdBindResourceHeapEXT" as BindHeap),
            push: function!(c"vkCmdPushDataEXT" as PushData),
            register_border: function!(c"vkRegisterCustomBorderColorEXT" as RegisterBorder),
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HeapPlace {
    pub(crate) address: u64,
    pub(crate) reserve_offset: u64,
    pub(crate) reserve_len: u64,
    pub(crate) len: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Heap {
    Resources,
    Samplers,
}

pub(crate) struct Heaps {
    device: vk::Device,
    most_anisotropy: u32,
    functions: Functions,
    properties: Properties,
    empty: [OnceLock<Option<Buffer>>; 2],
    borders: Mutex<FxHashMap<[u32; 4], u32>>,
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

impl Heaps {
    pub(super) fn can_serve(gpu: &Gpu) -> bool {
        const MOST_RESOURCES: u64 = 1_000_000;
        const PUSH_LEN: u64 = rikka_nt_shader::ROOT_WORDS as u64 * 4;
        if !gpu.finds_descriptors_in_heaps() {
            return false;
        }
        let properties = Properties::of(gpu);
        let layout = Layout::of(&properties);
        layout.resources + layout.step * MOST_RESOURCES <= properties.longest_resource_heap
            && [MOST_WITH_EMBEDDED, MOST_SAMPLERS].iter().all(|count| {
                properties.sampler_len * count + properties.sampler_reserve_beside(*count)
                    <= properties.longest_sampler_heap
            })
            && properties.longest_push >= PUSH_LEN
            && layout.step as usize <= Descriptor::LONGEST
    }

    pub(super) fn load(gpu: &Gpu, device: &ash::Device) -> Option<Self> {
        let functions = Functions::load(&gpu.instance, device.handle())?;
        let properties = Properties::of(gpu);
        tracing::debug!(?properties, "descriptor heaps");
        Some(Self {
            device: device.handle(),
            functions,
            most_anisotropy: gpu.most_anisotropy(),
            properties,
            empty: [const { OnceLock::new() }; 2],
            borders: Mutex::default(),
        })
    }

    pub(crate) fn layout(&self) -> Layout {
        Layout::of(&self.properties)
    }

    pub(crate) fn resource_reserve(&self) -> u64 {
        self.properties.resource_reserve
    }

    pub(crate) fn sampler_reserve_beside(&self, count: usize) -> u64 {
        self.properties.sampler_reserve_beside(count as u64)
    }

    pub(crate) fn len_of(&self, kind: vk::DescriptorType) -> usize {
        let len = match kind {
            vk::DescriptorType::SAMPLER => self.properties.sampler_len,
            vk::DescriptorType::SAMPLED_IMAGE | vk::DescriptorType::STORAGE_IMAGE => {
                self.properties.image_len
            }
            _ => self.properties.buffer_len,
        };
        len as usize
    }

    fn describe(&self, kind: vk::DescriptorType, data: *const c_void) -> Descriptor {
        Descriptor::written(self.len_of(kind), |to| self.describe_in(kind, data, to))
    }

    pub(crate) fn write_range(
        &self,
        kind: vk::DescriptorType,
        address: u64,
        len: u64,
        to: &mut [u8],
    ) {
        let range = DeviceRange { address, len };
        self.describe_in(kind, (&raw const range).cast(), to);
    }

    fn describe_in(&self, kind: vk::DescriptorType, data: *const c_void, to: &mut [u8]) {
        let resource = Resource {
            kind: named(kind::RESOURCE),
            next: std::ptr::null(),
            descriptor: kind,
            data,
        };
        let to = HostRange {
            address: to.as_mut_ptr().cast(),
            len: to.len(),
        };
        let written = unsafe { (self.functions.write_resources)(self.device, 1, &resource, &to) };
        if let Err(error) = written.result() {
            tracing::error!(?kind, "failed to write descriptor: {error}");
        }
    }

    pub(crate) fn nothing(&self, kind: vk::DescriptorType) -> &Descriptor {
        static NOTHING: OnceLock<[Descriptor; RESOURCE_KINDS.len()]> = OnceLock::new();
        let all = NOTHING
            .get_or_init(|| RESOURCE_KINDS.map(|kind| self.describe(kind, std::ptr::null())));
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
        let range = DeviceRange { address, len };
        let texels = Texels {
            kind: named(kind::TEXELS),
            next: std::ptr::null(),
            format,
            range,
        };
        let is_typed = matches!(
            kind,
            vk::DescriptorType::UNIFORM_TEXEL_BUFFER | vk::DescriptorType::STORAGE_TEXEL_BUFFER
        );
        if is_typed {
            self.describe(kind, (&raw const texels).cast())
        } else {
            self.describe(kind, (&raw const range).cast())
        }
    }

    pub(crate) fn image(
        &self,
        kind: vk::DescriptorType,
        view: &vk::ImageViewCreateInfo<'_>,
    ) -> Descriptor {
        let seen = SeenImage {
            kind: named(kind::IMAGE),
            next: std::ptr::null(),
            view: std::ptr::from_ref(view).cast(),
            layout: vk::ImageLayout::GENERAL,
        };
        self.describe(kind, (&raw const seen).cast())
    }

    pub(crate) fn bind(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        heap: Heap,
        place: Option<HeapPlace>,
    ) {
        let bind = match heap {
            Heap::Resources => self.functions.bind_resources,
            Heap::Samplers => self.functions.bind_samplers,
        };
        let Some(place) = place.or_else(|| self.empty(device, heap)) else {
            return;
        };
        let request = Bind {
            kind: named(kind::BIND),
            next: std::ptr::null(),
            range: DeviceRange {
                address: place.address,
                len: place.len,
            },
            reserve_offset: place.reserve_offset,
            reserve_len: place.reserve_len,
        };
        unsafe { bind(commands, &request) };
    }

    fn empty(&self, device: &Device, heap: Heap) -> Option<HeapPlace> {
        let len = match heap {
            Heap::Resources => self.properties.resource_reserve,
            Heap::Samplers => self.properties.sampler_reserve_beside(0),
        };
        let made = self.empty[heap as usize].get_or_init(|| {
            Buffer::new(device, len, Self::usage(), MemoryLocation::GpuOnly)
                .inspect_err(|error| tracing::error!("failed to make empty heap: {error}"))
                .ok()
        });
        let buffer = made.as_ref()?;
        Some(HeapPlace {
            address: buffer.address,
            reserve_offset: 0,
            reserve_len: len,
            len,
        })
    }

    pub(crate) fn usage() -> vk::BufferUsageFlags {
        BUFFER_USAGE | vk::BufferUsageFlags::STORAGE_BUFFER
    }

    pub(crate) fn push(&self, commands: vk::CommandBuffer, first: usize, words: &[u32]) {
        let request = Push {
            kind: named(kind::PUSH),
            next: std::ptr::null(),
            offset: size_of::<u32>() as u32 * first as u32,
            data: words.as_ptr().cast(),
            len: size_of_val(words),
        };
        unsafe { (self.functions.push)(commands, &request) };
    }
}

impl Properties {
    fn sampler_reserve_beside(&self, count: u64) -> u64 {
        if count > MOST_WITH_EMBEDDED {
            self.sampler_reserve
        } else {
            self.sampler_reserve_with_embedded
        }
    }

    fn of(gpu: &Gpu) -> Self {
        let mut told = Self {
            kind: named(kind::PROPERTIES),
            ..Self::default()
        };
        let mut properties = vk::PhysicalDeviceProperties2 {
            p_next: (&raw mut told).cast(),
            ..vk::PhysicalDeviceProperties2::default()
        };
        unsafe {
            gpu.instance
                .get_physical_device_properties2(gpu.physical, &mut properties);
        }
        told.next = 0;
        told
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
            .image_len
            .max(properties.buffer_len)
            .next_multiple_of(
                properties
                    .image_alignment
                    .max(properties.buffer_alignment)
                    .max(1),
            );
        let notes = properties.resource_reserve.next_multiple_of(HEAD_LEN);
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
    index: BorderIndex,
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
            index.next = first;
            color.p_next = std::ptr::from_ref(index).cast();
            first = std::ptr::from_ref(color).cast();
        }
        self.information.p_next = first;
    }
}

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

pub(crate) struct Mapped<'a> {
    list: MappingList,
    mappings: std::marker::PhantomData<&'a Mappings>,
}

fn mapping(set: u32, first: u32, count: u32, source: u32, data: Source) -> Mapping {
    const ALL: u32 = 0x7fff_ffff;
    Mapping {
        kind: named(kind::MAPPING),
        next: std::ptr::null(),
        set,
        first,
        count,
        resources: ALL,
        source,
        data,
    }
}

impl Mappings {
    pub(crate) fn list(&self) -> Mapped<'_> {
        Mapped {
            list: MappingList {
                kind: named(kind::MAPPINGS),
                next: std::ptr::null(),
                count: self.all.len() as u32,
                mappings: self.all.as_ptr(),
            },
            mappings: std::marker::PhantomData,
        }
    }
}

impl Heaps {
    pub(crate) fn mappings<'r>(
        &self,
        samplers: &[SamplerKey],
        roots: impl IntoIterator<Item = &'r Roots>,
    ) -> Result<Mappings, Error> {
        const AT_CONSTANT_OFFSET: u32 = 0;
        const AT_PUSHED_ADDRESS: u32 = 6;
        const WORD_LEN: u32 = 4;
        let layout = self.layout();
        let array = |set: u32, offset: u64, step: u64| {
            let source = ConstantOffset {
                offset: offset as u32,
                step: step as u32,
                embedded: std::ptr::null(),
                sampler_offset: 0,
                sampler_step: 0,
            };
            mapping(set, 0, 1, AT_CONSTANT_OFFSET, Source::of(source))
        };
        let mut all = vec![
            array(sets::RESOURCES, layout.resources, layout.step),
            array(sets::SAMPLERS, 0, self.properties.sampler_len),
            array(sets::NOTES, layout.notes, 0),
            array(sets::LONG_TEXELS, layout.long_texels, layout.step),
        ];
        let embedded = { samplers.iter() }.map(|sampler| self.embedded(sampler));
        let mut embedded = embedded.collect::<Result<Box<[_]>, _>>()?;
        for (binding, made) in (0..).zip(&mut embedded) {
            made.link();
            let source = ConstantOffset {
                offset: 0,
                step: 0,
                embedded: (&raw const made.information).cast(),
                sampler_offset: 0,
                sampler_step: 0,
            };
            let source = Source::of(source);
            all.push(mapping(
                sets::FIXED_SAMPLERS,
                binding,
                1,
                AT_CONSTANT_OFFSET,
                source,
            ));
        }
        let mut words: Vec<u32> = { roots.into_iter() }
            .flat_map(|roots| &roots.views)
            .filter(|view| view.kind == RangeKind::Constants)
            .map(|view| view.at)
            .collect();
        words.sort_unstable();
        words.dedup();
        all.extend(words.into_iter().map(|at| {
            let source = Source::of(at * WORD_LEN);
            mapping(sets::ROOT_CONSTANTS, at, 1, AT_PUSHED_ADDRESS, source)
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
            let mut index = 0;
            unsafe { (self.functions.register_border)(self.device, &color, vk::FALSE, &mut index) }
                .result()?;
            borders.insert(bits, index);
            index
        };
        Ok(Border {
            color,
            index: BorderIndex {
                kind: named(kind::BORDER),
                next: std::ptr::null(),
                index,
            },
        })
    }

    pub(crate) fn sampler(&self, sampler: &SamplerKey) -> Result<Descriptor, Error> {
        let mut made = self.embedded(sampler)?;
        made.link();
        let mut written = vk::Result::SUCCESS;
        let descriptor = Descriptor::written(self.len_of(vk::DescriptorType::SAMPLER), |bytes| {
            let to = HostRange {
                address: bytes.as_mut_ptr().cast(),
                len: bytes.len(),
            };
            written =
                unsafe { (self.functions.write_samplers)(self.device, 1, &made.information, &to) };
        });
        written.result()?;
        Ok(descriptor)
    }
}

impl Mapped<'_> {
    pub(super) fn chained_to<'s>(
        &'s mut self,
        stage: vk::PipelineShaderStageCreateInfo<'s>,
    ) -> vk::PipelineShaderStageCreateInfo<'s> {
        self.list.next = stage.p_next;
        vk::PipelineShaderStageCreateInfo {
            p_next: (&raw const self.list).cast(),
            ..stage
        }
    }
}
