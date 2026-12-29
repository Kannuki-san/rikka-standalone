use std::ffi::CStr;
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use ash::{ext, khr, vk};
use gpu_allocator::AllocationSizes;
use gpu_allocator::vulkan::{Allocator, AllocatorCreateDesc};
use rikka_nt_kernel::subsystem::performance_counter_at;
use rikka_nt_shader::Processor;
use rikka_sync::Mutex;

use super::abilities::Optional;
use super::binaries::{self, PipelineBinaries};
use super::generated::{self, Generated};
use super::heaps::{self, Heaps};
use super::kernels::Kernels;
use super::requirements::{EXTENSIONS, Needed};
use super::resolving::Resolving;
use super::samplers::Samplers;
use super::{Abilities, Descriptors, Error, Format, Gpu, budget, cuda, reachable};
use crate::shared::SharedSignal;
use crate::video::{self, Engine};

#[repr(C)]
struct AnyVertices {
    kind: vk::StructureType,
    next: *mut std::ffi::c_void,
    is_on: vk::Bool32,
}

impl AnyVertices {
    const EXTENSION: &CStr = c"VK_EXT_legacy_vertex_attributes";

    fn new() -> Self {
        const KIND: i32 = 1_000_495_000;
        Self {
            kind: vk::StructureType::from_raw(KIND),
            next: std::ptr::null_mut(),
            is_on: vk::TRUE,
        }
    }
}

const MOST_QUEUES: u32 = 4;
const OF_VIDEO: vk::QueueFlags = vk::QueueFlags::from_raw(
    vk::QueueFlags::VIDEO_DECODE_KHR.as_raw()
        | vk::QueueFlags::VIDEO_ENCODE_KHR.as_raw()
        | vk::QueueFlags::OPTICAL_FLOW_NV.as_raw(),
);

pub(crate) struct Queue {
    pub(crate) raw: Mutex<vk::Queue>,
    pub(crate) family: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Graphics,
    Compute,
    Copy,
}

pub(crate) struct RayCommands {
    pub(crate) structures: khr::acceleration_structure::Device,
    pub(crate) pipelines: khr::ray_tracing_pipeline::Device,
    pub(crate) indirect: khr::ray_tracing_maintenance1::Device,
}

impl RayCommands {
    fn new(instance: &ash::Instance, device: &ash::Device) -> Self {
        Self {
            structures: khr::acceleration_structure::Device::new(instance, device),
            pipelines: khr::ray_tracing_pipeline::Device::new(instance, device),
            indirect: khr::ray_tracing_maintenance1::Device::new(instance, device),
        }
    }
}

pub(crate) struct Device {
    pub(crate) gpu: &'static Gpu,
    pub(crate) raw: ash::Device,
    pub(crate) shaders: ext::shader_object::Device,
    pub(crate) binaries: Option<PipelineBinaries>,
    pub(crate) descriptor_buffers: ext::descriptor_buffer::Device,
    pub(crate) dynamic: ext::extended_dynamic_state3::Device,
    pub(crate) vertex_input: ext::vertex_input_dynamic_state::Device,
    pub(crate) dynamic2: ext::extended_dynamic_state2::Device,
    pub(crate) streams: ext::transform_feedback::Device,
    pub(crate) conditions: ext::conditional_rendering::Device,
    pub(crate) maintenance5: khr::maintenance5::Device,
    pub(crate) memory_fd: khr::external_memory_fd::Device,
    pub(crate) program_memory: Option<ext::external_memory_host::Device>,
    pub(crate) semaphore_fd: khr::external_semaphore_fd::Device,
    pub(crate) modifiers: ext::image_drm_format_modifier::Device,
    pub(crate) family: u32,
    pub(crate) families: Vec<u32>,
    pub(crate) copy_family: Option<u32>,
    queues: Vec<Queue>,
    pub(super) samplers: Samplers,
    pub(super) kernels: Kernels,
    pub(super) resolving: Resolving,
    pub(crate) generated: Option<Generated>,
    pub(crate) calibration: Option<ext::calibrated_timestamps::Device>,
    depth_bias: Option<ext::depth_bias_control::Device>,
    pub(crate) positions: Option<ext::sample_locations::Device>,
    pub(crate) meshes: Option<ext::mesh_shader::Device>,
    pub(crate) rates: Option<khr::fragment_shading_rate::Device>,
    pub(crate) rays: Option<RayCommands>,
    pub(crate) abilities: Abilities,
    pub(super) allocator: Mutex<Allocator>,
    pub(super) reachable: Option<Mutex<Allocator>>,
    pub(super) mapping: ash::Device,
    pub(crate) descriptors: Descriptors,
    pub(crate) heaps: Option<Heaps>,
    pub(crate) video: Option<Engine>,
}

impl Device {
    pub(crate) fn current() -> Option<&'static Self> {
        static CURRENT: OnceLock<Option<Device>> = OnceLock::new();
        CURRENT
            .get_or_init(|| {
                Self::open(Gpu::current()?)
                    .inspect_err(|error| tracing::error!("failed to open device: {error}"))
                    .ok()
            })
            .as_ref()
    }

    #[allow(clippy::too_many_lines)]
    fn open(gpu: &'static Gpu) -> Result<Self, Error> {
        let instance = &gpu.instance;
        let families =
            unsafe { instance.get_physical_device_queue_family_properties(gpu.physical) };
        let wanted = vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE;
        let family = families
            .iter()
            .position(|family| family.queue_flags.contains(wanted))
            .ok_or(Error::NoGpu)? as u32;
        let compute = families.iter().position(|family| {
            family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                && !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
        });
        let copy = families.iter().position(|family| {
            family.queue_flags.contains(vk::QueueFlags::TRANSFER)
                && !family.queue_flags.intersects(wanted | OF_VIDEO)
        });
        let all_bind_tiles = [Some(family as usize), compute, copy]
            .into_iter()
            .flatten()
            .all(|index| {
                families[index]
                    .queue_flags
                    .contains(vk::QueueFlags::SPARSE_BINDING)
            });
        let used: Vec<(u32, u32)> = [Some(family as usize), compute, copy]
            .into_iter()
            .flatten()
            .map(|index| {
                let count = families[index].queue_count.min(MOST_QUEUES);
                (index as u32, count)
            })
            .collect();
        let priorities = [1.0; MOST_QUEUES as usize];
        let decoding = video::find(gpu, &families);
        let queues: Vec<_> = used
            .iter()
            .map(|(family, count)| {
                vk::DeviceQueueCreateInfo::default()
                    .queue_family_index(*family)
                    .queue_priorities(&priorities[..*count as usize])
            })
            .chain(decoding.iter().map(|(family, _)| {
                vk::DeviceQueueCreateInfo::default()
                    .queue_family_index(*family)
                    .queue_priorities(&priorities[..1])
            }))
            .collect();
        let mut optional = Optional::default();
        let (mut abilities, extras) = Abilities::query(gpu, &mut optional);
        abilities.has_sparse_images &= all_bind_tiles;
        let copies_on = copy.or(compute).unwrap_or(family as usize);
        abilities.has_copy_timestamps = families[copies_on].timestamp_valid_bits != 0;
        let mut names = EXTENSIONS.map(CStr::as_ptr).to_vec();
        names.extend(extras.iter().map(|name| name.as_ptr()));
        let takes_any_vertices = gpu.has_extension(AnyVertices::EXTENSION);
        if takes_any_vertices {
            names.push(AnyVertices::EXTENSION.as_ptr());
        }
        let has_generated = gpu.has_extension(generated::EXTENSION);
        if has_generated {
            names.push(generated::EXTENSION.as_ptr());
        }
        if cuda::is_known(gpu) {
            names.extend(cuda::EXTENSIONS.map(CStr::as_ptr));
        }
        let mut decodes_vp9 = video::Vp9Feature::new();
        let video_names = decoding.as_ref().map_or(&[][..], |(_, names)| names);
        names.extend(video_names.iter().map(|name| name.as_ptr()));
        let needs_reachable = reachable::is_needed(gpu);
        if needs_reachable {
            names.extend(reachable::EXTENSIONS.map(CStr::as_ptr));
        }
        let has_heaps = Heaps::can_serve(gpu);
        if has_heaps {
            names.push(heaps::EXTENSION.as_ptr());
        }
        let has_binaries = gpu.links_shaders() && gpu.has_extension(binaries::EXTENSION);
        if has_binaries {
            names.push(binaries::EXTENSION.as_ptr());
        }
        let has_calibration = calibrates_clocks(gpu);
        if has_calibration {
            names.push(ext::calibrated_timestamps::NAME.as_ptr());
        }

        let has_program_memory = gpu.has_extension(ext::external_memory_host::NAME);
        if has_program_memory {
            names.push(ext::external_memory_host::NAME.as_ptr());
        }

        let mut dynamic2 = vk::PhysicalDeviceExtendedDynamicState2FeaturesEXT::default();
        let mut dynamic3 = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default();
        let mut vertex_input = vk::PhysicalDeviceVertexInputDynamicStateFeaturesEXT::default();
        let mut supported = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut dynamic2)
            .push_next(&mut dynamic3)
            .push_next(&mut vertex_input);
        unsafe { instance.get_physical_device_features2(gpu.physical, &mut supported) };
        if dynamic3.extended_dynamic_state3_sample_locations_enable == vk::FALSE {
            abilities.sample_grid = 0;
        }
        for next in [
            &mut dynamic2.p_next,
            &mut dynamic3.p_next,
            &mut vertex_input.p_next,
        ] {
            *next = std::ptr::null_mut();
        }
        let mut any_vertices = AnyVertices::new();
        if takes_any_vertices {
            vertex_input.p_next = (&raw mut any_vertices).cast();
        }
        let mut needed = Needed::turned_on();
        needed.first.storage_buffer16_bit_access = abilities.has_short_numbers.into();
        needed.second.shader_float16 = abilities.has_short_numbers.into();
        needed.second.shader_buffer_int64_atomics = abilities.has_long_atomics.into();
        needed.second.shader_shared_int64_atomics = abilities.has_shared_long_atomics.into();
        needed.third.subgroup_size_control = abilities.has_waves.into();
        needed.third.compute_full_subgroups = abilities.has_waves.into();
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .features(gpu.features)
            .push_next(&mut dynamic2)
            .push_next(&mut dynamic3)
            .push_next(&mut vertex_input);
        features.p_next = needed.link(features.p_next);
        let mut commands = generated::Features::new();
        if has_generated {
            commands.next = features.p_next;
            features.p_next = (&raw mut commands).cast();
        }
        let mut in_heaps = heaps::Features::new();
        if has_heaps {
            in_heaps.next = features.p_next;
            features.p_next = (&raw mut in_heaps).cast();
        }
        let mut captures = binaries::Features::new();
        if has_binaries {
            captures.next = features.p_next;
            features.p_next = (&raw mut captures).cast();
        }
        let mut placed = reachable::features();
        if needs_reachable {
            placed.p_next = features.p_next;
            features.p_next = (&raw mut placed).cast();
        }
        if video_names.contains(&video::VP9_DECODING) {
            decodes_vp9.next = features.p_next;
            features.p_next = (&raw mut decodes_vp9).cast();
        }
        (features.p_next, _) = optional.link(gpu, features.p_next);
        let mut information = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&names)
            .push_next(&mut features);
        let mut own_cache = binaries::OwnCache::turned_off(gpu);
        if has_binaries {
            own_cache.next = information.p_next;
            information.p_next = (&raw const own_cache).cast();
        }
        let raw = unsafe { instance.create_device(gpu.physical, &information, None)? };

        let allocator = |device: ash::Device, sizes: AllocationSizes| {
            Allocator::new(&AllocatorCreateDesc {
                instance: instance.clone(),
                device,
                physical_device: gpu.physical,
                debug_settings: gpu_allocator::AllocatorDebugSettings::default(),
                buffer_device_address: true,
                allocation_sizes: sizes,
            })
            .map(Mutex::new)
        };
        let mapping = if needs_reachable {
            reachable::device(instance, &raw)
        } else {
            raw.clone()
        };
        let reachable = if needs_reachable {
            const BLOCK_LEN: u64 = 16 << 20;
            let sizes = AllocationSizes::new(BLOCK_LEN, BLOCK_LEN);
            let limited = budget::limited::<{ budget::REACHABLE }>(gpu, &mapping);
            Some(allocator(limited, sizes)?)
        } else {
            None
        };
        const BLOCK_LEN: u64 = 64 << 20;
        let limited = budget::limited::<{ budget::PLAIN }>(gpu, &raw);
        let allocator = allocator(limited, AllocationSizes::new(BLOCK_LEN, BLOCK_LEN))?;
        let descriptor_buffers = ext::descriptor_buffer::Device::new(instance, &raw);
        let families: Vec<u32> = used.iter().map(|(family, _)| *family).collect();
        let video = decoding
            .map(|(family, _)| -> Result<_, Error> {
                Ok(Engine::new(
                    gpu,
                    &raw,
                    family,
                    &families,
                    timeline(&raw, 0)?,
                ))
            })
            .transpose()?;
        Ok(Self {
            video,
            shaders: ext::shader_object::Device::new(instance, &raw),
            binaries: if has_binaries {
                PipelineBinaries::load(instance, &raw)
            } else {
                None
            },
            dynamic: ext::extended_dynamic_state3::Device::new(instance, &raw),
            vertex_input: ext::vertex_input_dynamic_state::Device::new(instance, &raw),
            dynamic2: ext::extended_dynamic_state2::Device::new(instance, &raw),
            streams: ext::transform_feedback::Device::new(instance, &raw),
            conditions: ext::conditional_rendering::Device::new(instance, &raw),
            maintenance5: khr::maintenance5::Device::new(instance, &raw),
            memory_fd: khr::external_memory_fd::Device::new(instance, &raw),
            program_memory: has_program_memory
                .then(|| ext::external_memory_host::Device::new(instance, &raw)),
            semaphore_fd: khr::external_semaphore_fd::Device::new(instance, &raw),
            modifiers: ext::image_drm_format_modifier::Device::new(instance, &raw),
            descriptors: Descriptors::new(gpu, &raw, &descriptor_buffers)?,
            heaps: has_heaps.then(|| Heaps::load(gpu, &raw)).flatten(),
            descriptor_buffers,
            queues: used
                .iter()
                .flat_map(|(family, count)| (0..*count).map(|index| (*family, index)))
                .map(|(family, index)| Queue {
                    raw: Mutex::new(unsafe { raw.get_device_queue(family, index) }),
                    family,
                })
                .collect(),
            families,
            copy_family: copy.map(|index| index as u32),
            samplers: Samplers::default(),
            kernels: Kernels::default(),
            resolving: Resolving::default(),
            generated: has_generated
                .then(|| Generated::load(instance, &raw))
                .flatten(),
            calibration: has_calibration
                .then(|| ext::calibrated_timestamps::Device::new(instance, &raw)),
            depth_bias: abilities
                .has_depth_bias_units
                .then(|| ext::depth_bias_control::Device::new(instance, &raw)),
            positions: (abilities.sample_grid > 0)
                .then(|| ext::sample_locations::Device::new(instance, &raw)),
            meshes: abilities
                .has_meshes
                .then(|| ext::mesh_shader::Device::new(instance, &raw)),
            rates: abilities
                .has_shading_rates
                .then(|| khr::fragment_shading_rate::Device::new(instance, &raw)),
            rays: abilities.has_rays.then(|| RayCommands::new(instance, &raw)),
            abilities,
            allocator,
            reachable,
            mapping,
            family,
            gpu,
            raw,
        })
    }

    pub(crate) fn memory_kind(&self, fitting: u32, wanted: vk::MemoryPropertyFlags) -> Option<u32> {
        let kinds = self.gpu.memory.memory_types_as_slice();
        let fits = |(index, kind): &(usize, &vk::MemoryType)| {
            fitting & 1 << index != 0 && kind.property_flags.contains(wanted)
        };
        let found = kinds.iter().enumerate().find(fits)?;
        Some(found.0 as u32)
    }

    pub(crate) fn create_buffer(
        &self,
        len: u64,
        usage: vk::BufferUsageFlags,
        flags: vk::BufferCreateFlags,
        source: vk::ExternalMemoryHandleTypeFlags,
    ) -> Result<vk::Buffer, Error> {
        let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let mut all_usage = vk::BufferUsageFlags2CreateInfoKHR::default()
            .usage(vk::BufferUsageFlags2KHR::from_raw(usage.as_raw().into()));
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(source);
        let mut information = vk::BufferCreateInfo::default()
            .size(len)
            .flags(flags)
            .push_next(&mut all_usage);
        if !source.is_empty() {
            information = information.push_next(&mut external);
        }
        if self.families.len() > 1 {
            information = information
                .sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&self.families);
        }
        Ok(unsafe { self.raw.create_buffer(&information, None)? })
    }

    pub(crate) fn timeline_from(&self, value: u64) -> Result<vk::Semaphore, Error> {
        timeline(&self.raw, value)
    }

    pub(crate) fn exported_timeline(
        &self,
        value: u64,
    ) -> Result<(vk::Semaphore, SharedSignal), Error> {
        let mut export = vk::ExportSemaphoreCreateInfo::default().handle_types(OF_FILE);
        let semaphore = timeline_with(&self.raw, value, &mut export)?;
        let request = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(OF_FILE);
        let file = unsafe { self.semaphore_fd.get_semaphore_fd(&request) }
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore, None) })?;
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        Ok((semaphore, SharedSignal::new(file)))
    }

    pub(crate) fn imported_timeline(&self, signal: &SharedSignal) -> Result<vk::Semaphore, Error> {
        let file = signal.file()?;
        let semaphore = self.timeline_from(0)?;
        let information = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(OF_FILE)
            .fd(file.as_raw_fd());
        unsafe { self.semaphore_fd.import_semaphore_fd(&information) }
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore, None) })?;
        let _ = file.into_raw_fd();
        Ok(semaphore)
    }

    pub(crate) fn main_queue(&self) -> &Queue {
        &self.queues[0]
    }

    pub(crate) fn queue(&self, work: Work) -> &Queue {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let family = match work {
            Work::Graphics => self.families[0],
            Work::Compute => self.families.get(1).copied().unwrap_or(self.families[0]),
            Work::Copy => self.families.last().copied().unwrap_or(self.families[0]),
        };
        let fitting: Vec<&Queue> = self
            .queues
            .iter()
            .filter(|queue| queue.family == family)
            .collect();
        fitting[NEXT.fetch_add(1, Ordering::Relaxed) % fitting.len()]
    }

    pub(crate) fn clock_frequency(&self) -> u64 {
        const NANOSECONDS: f64 = 1e9;
        (NANOSECONDS / f64::from(self.gpu.properties.limits.timestamp_period)).round() as u64
    }

    pub(crate) fn processor(&self) -> Processor {
        Processor {
            has_byte_pointers: self.abilities.has_byte_pointers,
            keeps_special_numbers: self.abilities.keeps_special_numbers,
            binds_root_constants: self.heaps.is_some(),
            notes_long_texels: self.heaps.is_some(),
            derives_as_khronos: self.abilities.derives_as_khronos,
        }
    }

    pub(crate) fn clocks(&self) -> Result<Option<(u64, u64)>, Error> {
        let Some(calibration) = &self.calibration else {
            return Ok(None);
        };
        let wanted =
            CLOCKS.map(|domain| vk::CalibratedTimestampInfoEXT::default().time_domain(domain));
        let (times, _) = unsafe { calibration.get_calibrated_timestamps(&wanted)? };
        Ok(Some((times[0], performance_counter_at(times[1]) as u64)))
    }

    pub(crate) fn bias_depth(
        &self,
        commands: vk::CommandBuffer,
        format: Option<Format>,
        [bias, clamp, slope]: [f32; 3],
    ) {
        let is_stand_in = format.is_some_and(|format| format.is_real_for_24_bits());
        match self.depth_bias.as_ref().filter(|_| is_stand_in) {
            Some(control) => {
                let mut units = vk::DepthBiasRepresentationInfoEXT::default()
                    .depth_bias_representation(
                        vk::DepthBiasRepresentationEXT::LEAST_REPRESENTABLE_VALUE_FORCE_UNORM,
                    );
                let information = vk::DepthBiasInfoEXT::default()
                    .depth_bias_constant_factor(bias)
                    .depth_bias_clamp(clamp)
                    .depth_bias_slope_factor(slope)
                    .push_next(&mut units);
                unsafe { (control.fp().cmd_set_depth_bias2_ext)(commands, &raw const information) };
            }
            None => unsafe {
                self.raw.cmd_set_depth_bias(commands, bias, clamp, slope);
            },
        }
    }

    pub(crate) fn wait_until_idle(&self) {
        let _queues: Vec<_> = self.queues.iter().map(|queue| queue.raw.lock()).collect();
        if let Err(error) = unsafe { self.raw.device_wait_idle() } {
            tracing::error!("failed to wait for graphics processor: {error}");
        }
    }

    pub(crate) fn wait_for(&self, timeline: vk::Semaphore, count: u64) {
        let (semaphores, values) = ([timeline], [count]);
        let information = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        if let Err(error) = unsafe { self.raw.wait_semaphores(&information, u64::MAX) } {
            tracing::error!("failed to wait for graphics processor: {error}");
        }
    }
}

const CLOCKS: [vk::TimeDomainEXT; 2] = [
    vk::TimeDomainEXT::DEVICE,
    vk::TimeDomainEXT::CLOCK_MONOTONIC,
];

fn calibrates_clocks(gpu: &Gpu) -> bool {
    if !gpu.has_extension(ext::calibrated_timestamps::NAME) {
        return false;
    }
    let queries = ext::calibrated_timestamps::Instance::new(gpu.entry(), &gpu.instance);
    let known = unsafe { queries.get_physical_device_calibrateable_time_domains(gpu.physical) };
    known.is_ok_and(|known| CLOCKS.iter().all(|clock| known.contains(clock)))
}

const OF_FILE: vk::ExternalSemaphoreHandleTypeFlags =
    vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD;

fn timeline(device: &ash::Device, value: u64) -> Result<vk::Semaphore, Error> {
    let mut nothing = vk::ExportSemaphoreCreateInfo::default();
    timeline_with(device, value, &mut nothing)
}

fn timeline_with(
    device: &ash::Device,
    value: u64,
    export: &mut vk::ExportSemaphoreCreateInfo<'_>,
) -> Result<vk::Semaphore, Error> {
    let mut kind = vk::SemaphoreTypeCreateInfo::default()
        .semaphore_type(vk::SemaphoreType::TIMELINE)
        .initial_value(value);
    let information = vk::SemaphoreCreateInfo::default()
        .push_next(&mut kind)
        .push_next(export);
    Ok(unsafe { device.create_semaphore(&information, None)? })
}

impl std::fmt::Debug for Device {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Device").finish_non_exhaustive()
    }
}
