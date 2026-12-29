use std::mem::ManuallyDrop;
use std::sync::Arc;

use rikka_vulkan::{Device, Instance, vk};
use vk::Extension;

use crate::core::caps::{DeviceProperties, Features, REQUIRED_EXTENSIONS};
use crate::core::fault::FaultReport;
use crate::core::heap::DescriptorHeap;
use crate::core::instance::VulkanInstance;
use crate::core::memory::{DeviceMemory, MemoryFeatures};
use crate::core::pipeline_cache::PipelineCache;
use crate::core::ray_support::{self, RayTracing};
use crate::core::video_support::{self, VideoSupport};
use crate::error::Result;

use super::queues::QueuePlan;
use super::request::DeviceRequest;
use super::selection::{Candidate, supports_pageable_memory, unifies_image_layouts};
use super::{Interop, RenderDevice};

impl RenderDevice {
    pub fn new(instance: VulkanInstance, request: DeviceRequest) -> Result<Self> {
        let candidate = Self::pick_physical_device(&instance, request)?;
        let video = detect_video(&instance, &candidate, request);
        let plan = QueuePlan::new(&instance, &candidate, request, video.as_ref());
        let enabled = Enabled::negotiate(instance.handle(), &candidate, request, video.as_ref());
        let features = Features::required().with_half_floats(&candidate.features);
        let created = Unfinished(Some(create_device(
            instance.handle(),
            &candidate,
            request,
            &plan.queue_infos(candidate.queue_family, video.as_ref()),
            &enabled,
            features.clone(),
        )?));
        let device = created.device().clone();
        let queues = plan.take_queues(&device, candidate.queue_family);
        let physical = candidate.physical;

        let properties = DeviceProperties::query(instance.handle(), physical);
        let memory = DeviceMemory::new(instance.handle(), physical, &device, enabled.memory);
        let pipeline_cache = PipelineCache::open(&device, &instance, physical)?;
        let heap = DescriptorHeap::new(
            &device,
            &memory,
            &properties.heap,
            properties.limits.max_sampler_anisotropy,
        )
        .inspect_err(|_| unsafe { pipeline_cache.close() })?;
        created.finish();

        let built = Self {
            names_objects: instance.has_extension(Extension::ExtDebugUtils),
            ray_tracing: enabled
                .ray_tracing
                .then(|| RayTracing::new(instance.handle(), physical)),
            fault: FaultReport::new(instance.handle(), physical, enabled.faults),
            instance,
            physical,
            queue_family: candidate.queue_family,
            device,
            graphics: queues.graphics,
            background: queues.background,
            transfer: queues.transfer,
            heap: ManuallyDrop::new(heap),
            memory: ManuallyDrop::new(memory),
            pipeline_cache,
            properties,
            features: Arc::new(features),
            extensions: enabled.extensions,
            video,
            interop: Interop::open(&candidate),
        };
        built.set_object_name(built.graphics.handle(), "rikka.queue.graphics");
        if let Some(background) = &built.background {
            built.set_object_name(background.queue.handle(), "rikka.queue.background");
        }
        if let Some(transfer) = &built.transfer {
            built.set_object_name(transfer.queue.handle(), "rikka.queue.transfer");
        }
        built.set_object_name(built.pipeline_cache.handle(), "rikka.pipeline_cache");
        Ok(built)
    }
}

/// Destroys a device whose other parts could not be made.
struct Unfinished(Option<Device>);

impl Unfinished {
    fn device(&self) -> &Device {
        self.0
            .as_ref()
            .expect("a device is there until it is finished")
    }

    fn finish(mut self) {
        self.0 = None;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(device) = &self.0 {
            unsafe { device.destroy_device() };
        }
    }
}

struct Enabled {
    extensions: vk::ExtensionSet,
    memory: MemoryFeatures,
    ray_tracing: bool,
    faults: bool,
}

impl Enabled {
    fn negotiate(
        instance: &Instance,
        candidate: &Candidate,
        request: DeviceRequest,
        video: Option<&VideoSupport>,
    ) -> Self {
        let offered = &candidate.extensions;
        let physical = candidate.physical;
        let mut extensions = vk::ExtensionSet::from_iter(REQUIRED_EXTENSIONS);
        if let Some(support) = video {
            extensions.extend(support.extensions.iter());
        }
        #[cfg(unix)]
        if let Some(support) = &candidate.dmabuf {
            extensions.extend(support.extensions.iter());
        }
        #[cfg(windows)]
        if let Some(presentation) = candidate.presentation {
            extensions.extend(presentation.extensions());
        }
        let memory = MemoryFeatures {
            budget: offered.contains(Extension::ExtMemoryBudget),
            pageable: supports_pageable_memory(instance, physical, offered),
        };
        if memory.budget {
            extensions.insert(Extension::ExtMemoryBudget);
        }
        if memory.pageable {
            extensions.insert(Extension::ExtMemoryPriority);
            extensions.insert(Extension::ExtPageableDeviceLocalMemory);
        }
        if unifies_image_layouts(instance, physical, offered) {
            extensions.insert(Extension::KhrUnifiedImageLayouts);
        }
        let ray_tracing =
            request.ray_tracing && ray_support::supported(instance, physical, offered);
        if request.ray_tracing && !ray_tracing {
            tracing::info!("{} does not support ray queries", candidate.name);
        }
        if ray_tracing {
            extensions.extend(ray_support::EXTENSIONS);
        }
        if candidate.faults {
            extensions.insert(Extension::KhrDeviceFault);
        }
        Self {
            extensions,
            memory,
            ray_tracing,
            faults: candidate.faults,
        }
    }
}

fn detect_video(
    instance: &VulkanInstance,
    candidate: &Candidate,
    request: DeviceRequest,
) -> Option<VideoSupport> {
    if !request.video.any() {
        return None;
    }
    let video = video_support::detect(
        instance.handle(),
        candidate.physical,
        candidate.queue_family,
        &candidate.extensions,
        request.video,
    );
    match &video {
        Some(support) => tracing::info!(
            "Vulkan Video enabled: {:?}, {} extra queue families",
            support.extensions,
            support.families.len()
        ),
        None => tracing::info!("Vulkan Video not supported; video will be coded in software"),
    }
    video
}

fn create_device(
    instance: &Instance,
    candidate: &Candidate,
    request: DeviceRequest,
    queue_infos: &[vk::DeviceQueueCreateInfo<'_>],
    enabled: &Enabled,
    mut features: Features,
) -> Result<Device> {
    let mut video_maintenance1 =
        vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default().video_maintenance1(true);
    let mut full_chroma =
        vk::PhysicalDeviceYcbcr2Plane444FormatsFeaturesEXT::default().ycbcr2plane444_formats(true);
    let mut vp9 = vk::PhysicalDeviceVideoDecodeVP9FeaturesKHR::default().video_decode_vp9(true);
    let mut memory_priority =
        vk::PhysicalDeviceMemoryPriorityFeaturesEXT::default().memory_priority(true);
    let mut pageable_memory = vk::PhysicalDevicePageableDeviceLocalMemoryFeaturesEXT::default()
        .pageable_device_local_memory(true);
    let mut unified_layouts =
        vk::PhysicalDeviceUnifiedImageLayoutsFeaturesKHR::default().unified_image_layouts(true);
    let mut structures =
        vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
    let mut ray_query = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
    let mut faults = vk::PhysicalDeviceFaultFeaturesKHR::default().device_fault(true);

    let names = enabled.extensions.names();
    let has = |extension| enabled.extensions.contains(extension);
    let mut info = features.enable(vk::DeviceCreateInfo::default().enabled_extension_names(&names));
    if has(Extension::KhrVideoMaintenance1) {
        info = info.push_next(&mut video_maintenance1);
    }
    if has(Extension::ExtYcbcr2plane444Formats) {
        info = info.push_next(&mut full_chroma);
    }
    if has(Extension::KhrVideoDecodeVp9) {
        info = info.push_next(&mut vp9);
    }
    if enabled.memory.pageable {
        info = info
            .push_next(&mut memory_priority)
            .push_next(&mut pageable_memory);
    }
    if has(Extension::KhrUnifiedImageLayouts) {
        info = info.push_next(&mut unified_layouts);
    }
    if enabled.ray_tracing {
        info = info.push_next(&mut structures).push_next(&mut ray_query);
    }
    if enabled.faults {
        info = info.push_next(&mut faults);
    }

    let create = |queues: &[vk::DeviceQueueCreateInfo<'_>]| unsafe {
        instance.create_device(candidate.physical, &info.queue_create_infos(queues))
    };
    if !request.prioritized {
        return Ok(create(queue_infos)?);
    }
    let mut high = vk::DeviceQueueGlobalPriorityCreateInfo::default()
        .global_priority(vk::QueueGlobalPriority::HIGH);
    let mut raised = queue_infos.to_vec();
    raised[0] = raised[0].push_next(&mut high);
    match create(&raised) {
        Err(
            refused @ (vk::Result::ERROR_NOT_PERMITTED | vk::Result::ERROR_INITIALIZATION_FAILED),
        ) => {
            tracing::info!("high queue priority refused, using normal priority: {refused}");
            Ok(create(queue_infos)?)
        }
        created => Ok(created?),
    }
}
