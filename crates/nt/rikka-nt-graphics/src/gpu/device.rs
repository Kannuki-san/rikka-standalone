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
use super::resolving::Resolving;
use super::samplers::Samplers;
use super::{Abilities, Descriptors, Error, Gpu, budget, cuda, reachable};
use crate::shared::SharedSignal;
use crate::video::{self, Engine};

const EXTENSIONS: [&CStr; 19] = [
    ext::mutable_descriptor_type::NAME,
    ext::extended_dynamic_state2::NAME,
    ext::extended_dynamic_state3::NAME,
    ext::vertex_input_dynamic_state::NAME,
    ext::shader_object::NAME,
    ext::descriptor_buffer::NAME,
    ext::robustness2::NAME,
    ext::custom_border_color::NAME,
    ext::transform_feedback::NAME,
    ext::depth_clip_enable::NAME,
    ext::vertex_attribute_divisor::NAME,
    ext::conditional_rendering::NAME,
    ext::image_drm_format_modifier::NAME,
    ext::external_memory_dma_buf::NAME,
    ext::queue_family_foreign::NAME,
    khr::external_memory_fd::NAME,
    khr::external_semaphore_fd::NAME,
    khr::maintenance5::NAME,
    khr::push_descriptor::NAME,
];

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
    queues: Vec<Queue>,
    pub(super) samplers: Samplers,
    pub(super) kernels: Kernels,
    pub(super) resolving: Resolving,
    pub(crate) generated: Option<Generated>,
    pub(crate) calibration: Option<ext::calibrated_timestamps::Device>,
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
        let has_calibration = gpu.has_extension(ext::calibrated_timestamps::NAME);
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
        let supported = supported.features;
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
        let mut features11 = vk::PhysicalDeviceVulkan11Features::default()
            .shader_draw_parameters(true)
            .storage_buffer16_bit_access(abilities.has_short_numbers)
            .sampler_ycbcr_conversion(true)
            .multiview(true);
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default()
            .timeline_semaphore(true)
            .buffer_device_address(true)
            .sampler_mirror_clamp_to_edge(true)
            .sampler_filter_minmax(true)
            .shader_output_layer(true)
            .shader_output_viewport_index(true)
            .host_query_reset(true)
            .draw_indirect_count(true)
            .scalar_block_layout(true)
            .descriptor_indexing(true)
            .shader_float16(abilities.has_short_numbers)
            .shader_buffer_int64_atomics(abilities.has_long_atomics)
            .shader_shared_int64_atomics(abilities.has_shared_long_atomics)
            .runtime_descriptor_array(true)
            .descriptor_binding_variable_descriptor_count(true)
            .shader_uniform_buffer_array_non_uniform_indexing(true)
            .shader_sampled_image_array_non_uniform_indexing(true)
            .shader_storage_buffer_array_non_uniform_indexing(true)
            .shader_storage_image_array_non_uniform_indexing(true)
            .shader_uniform_texel_buffer_array_non_uniform_indexing(true)
            .shader_storage_texel_buffer_array_non_uniform_indexing(true);
        let mut features13 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true)
            .maintenance4(true)
            .robust_image_access(true)
            .subgroup_size_control(abilities.has_waves)
            .compute_full_subgroups(abilities.has_waves)
            .shader_integer_dot_product(true)
            .shader_demote_to_helper_invocation(true);
        let mut shader_object =
            vk::PhysicalDeviceShaderObjectFeaturesEXT::default().shader_object(true);
        let mut descriptor_buffer =
            vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default().descriptor_buffer(true);
        let mut mutable = vk::PhysicalDeviceMutableDescriptorTypeFeaturesEXT::default()
            .mutable_descriptor_type(true);
        let mut robustness = vk::PhysicalDeviceRobustness2FeaturesEXT::default()
            .robust_buffer_access2(true)
            .robust_image_access2(true)
            .null_descriptor(true);
        let mut border = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default()
            .custom_border_colors(true)
            .custom_border_color_without_format(true);
        let mut feedback = vk::PhysicalDeviceTransformFeedbackFeaturesEXT::default()
            .transform_feedback(true)
            .geometry_streams(true);
        let mut conditional = vk::PhysicalDeviceConditionalRenderingFeaturesEXT::default()
            .conditional_rendering(true);
        let mut clip =
            vk::PhysicalDeviceDepthClipEnableFeaturesEXT::default().depth_clip_enable(true);
        let mut divisor = vk::PhysicalDeviceVertexAttributeDivisorFeaturesEXT::default()
            .vertex_attribute_instance_rate_divisor(true)
            .vertex_attribute_instance_rate_zero_divisor(true);
        let mut maintenance5 =
            vk::PhysicalDeviceMaintenance5FeaturesKHR::default().maintenance5(true);
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .features(supported)
            .push_next(&mut features11)
            .push_next(&mut features12)
            .push_next(&mut features13)
            .push_next(&mut shader_object)
            .push_next(&mut descriptor_buffer)
            .push_next(&mut robustness)
            .push_next(&mut mutable)
            .push_next(&mut border)
            .push_next(&mut feedback)
            .push_next(&mut clip)
            .push_next(&mut conditional)
            .push_next(&mut dynamic2)
            .push_next(&mut dynamic3)
            .push_next(&mut vertex_input)
            .push_next(&mut divisor)
            .push_next(&mut maintenance5);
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
            samplers: Samplers::default(),
            kernels: Kernels::default(),
            resolving: Resolving::default(),
            generated: has_generated
                .then(|| Generated::load(instance, &raw))
                .flatten(),
            calibration: has_calibration
                .then(|| ext::calibrated_timestamps::Device::new(instance, &raw)),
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
        }
    }

    pub(crate) fn clocks(&self) -> Result<(u64, u64), Error> {
        let Some(calibration) = &self.calibration else {
            return Ok((0, 0));
        };
        let wanted = [
            vk::TimeDomainEXT::DEVICE,
            vk::TimeDomainEXT::CLOCK_MONOTONIC,
        ]
        .map(|domain| vk::CalibratedTimestampInfoEXT::default().time_domain(domain));
        let (times, _) = unsafe { calibration.get_calibrated_timestamps(&wanted)? };
        Ok((times[0], performance_counter_at(times[1]) as u64))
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
