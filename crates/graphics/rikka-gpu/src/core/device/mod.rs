mod creation;
mod queues;
mod request;
mod selection;

use std::ffi::CString;
use std::mem::ManuallyDrop;
use std::sync::Arc;

use rikka_vulkan::{Device, vk};

use crate::core::caps::{DeviceProperties, Features};
#[cfg(unix)]
use crate::core::dmabuf_support::{DmabufSupport, DrmNodeIds};
use crate::core::fault::FaultReport;
use crate::core::heap::DescriptorHeap;
use crate::core::instance::VulkanInstance;
use crate::core::memory::{Allocation, DeviceMemory, HeapBudget};
use crate::core::pipeline_cache::{PersistentCache, PipelineCache};
use crate::core::queue_lock::LockedQueue;
use crate::core::ray_support::RayTracing;
use crate::core::video_support::VideoSupport;
use crate::error::{Error, Result};
#[cfg(windows)]
use crate::win32::Presentation;

use queues::FamilyQueue;

pub use request::DeviceRequest;
#[cfg(unix)]
pub use request::DrmNode;

/// How many bytes shaders can be pushed.
pub const PUSH_SIZE: usize = 256;

pub struct RenderDevice {
    instance: VulkanInstance,
    physical: vk::PhysicalDevice,
    queue_family: u32,
    device: Device,
    graphics: LockedQueue,
    background: Option<FamilyQueue>,
    transfer: Option<FamilyQueue>,
    heap: ManuallyDrop<DescriptorHeap>,
    memory: ManuallyDrop<DeviceMemory>,
    pipeline_cache: PipelineCache,
    properties: DeviceProperties,
    features: Arc<Features>,
    extensions: vk::ExtensionSet,
    video: Option<VideoSupport>,
    interop: Interop,
    names_objects: bool,
    ray_tracing: Option<RayTracing>,
    fault: FaultReport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueRole {
    Graphics,
    Background,
    Transfer,
}

#[cfg(unix)]
pub(crate) struct Interop {
    pub(crate) dmabuf: Option<DmabufSupport>,
    pub(crate) drm_nodes: Option<DrmNodeIds>,
    pub(crate) implicit: std::sync::OnceLock<Option<rikka_implicit_modifier::Resolver>>,
}

#[cfg(windows)]
pub(crate) struct Interop {
    pub(crate) presentation: Option<Presentation>,
}

impl Interop {
    #[cfg(unix)]
    fn open(candidate: &selection::Candidate) -> Self {
        if let Some(support) = &candidate.dmabuf {
            tracing::info!(
                export = support.sync_file_export,
                import = support.sync_file_import,
                "dmabuf import enabled"
            );
        }
        Self {
            dmabuf: candidate.dmabuf.clone(),
            drm_nodes: candidate.drm_nodes,
            implicit: std::sync::OnceLock::new(),
        }
    }

    #[cfg(windows)]
    fn open(candidate: &selection::Candidate) -> Self {
        if candidate.presentation.is_none() {
            tracing::warn!("{} cannot present to windows", candidate.name);
        }
        Self {
            presentation: candidate.presentation,
        }
    }
}

impl RenderDevice {
    pub fn instance(&self) -> &VulkanInstance {
        &self.instance
    }

    pub fn physical(&self) -> vk::PhysicalDevice {
        self.physical
    }

    pub fn handle(&self) -> &Device {
        &self.device
    }

    pub(crate) fn graphics_queue(&self) -> &LockedQueue {
        &self.graphics
    }

    pub fn queue_family(&self) -> u32 {
        self.queue_family
    }

    pub(crate) fn background_queue(&self) -> (&LockedQueue, u32) {
        match &self.background {
            Some(background) => (&background.queue, background.family),
            None => (&self.graphics, self.queue_family),
        }
    }

    pub(crate) fn transfer_family(&self) -> Option<u32> {
        self.transfer.as_ref().map(|transfer| transfer.family)
    }

    fn queue(&self, role: QueueRole) -> &LockedQueue {
        match role {
            QueueRole::Graphics => &self.graphics,
            QueueRole::Background => self.background_queue().0,
            QueueRole::Transfer => self
                .transfer
                .as_ref()
                .map_or(&self.graphics, |transfer| &transfer.queue),
        }
    }

    pub fn submit(
        &self,
        role: QueueRole,
        batches: &[vk::SubmitInfo2<'_>],
        fence: vk::Fence,
    ) -> Result<()> {
        self.queue(role)
            .submit(&self.device, batches, fence)
            .inspect_err(|result| self.observe_loss(*result))?;
        Ok(())
    }

    pub(crate) fn observe_loss(&self, result: vk::Result) {
        self.fault.observe(&self.device, result);
    }

    pub fn build_graphics_pipeline(
        &self,
        info: &vk::GraphicsPipelineCreateInfo<'_>,
    ) -> Result<vk::Pipeline> {
        self.pipeline_cache
            .build(|cache, feedback| {
                let mut asked = vk::PipelineCreationFeedbackCreateInfo::default()
                    .pipeline_creation_feedback(feedback);
                let mut flags = heap_flags();
                let info = info.push_next(&mut asked).push_next(&mut flags);
                unsafe { self.device.create_graphics_pipeline(cache, &info) }
            })
            .map_err(Error::from)
    }

    pub(crate) fn build_compute_pipeline(
        &self,
        info: &vk::ComputePipelineCreateInfo<'_>,
    ) -> Result<vk::Pipeline> {
        self.pipeline_cache
            .build(|cache, feedback| {
                let mut asked = vk::PipelineCreationFeedbackCreateInfo::default()
                    .pipeline_creation_feedback(feedback);
                let mut flags = heap_flags();
                let info = info.push_next(&mut asked).push_next(&mut flags);
                unsafe { self.device.create_compute_pipeline(cache, &info) }
            })
            .map_err(Error::from)
    }

    #[cfg(unix)]
    pub(crate) fn memory_types(&self) -> vk::PhysicalDeviceMemoryProperties {
        unsafe { self.instance.handle().device_memory(self.physical) }
    }

    /// What images of a format can be used for.
    pub fn features_of(&self, format: vk::Format) -> vk::FormatFeatureFlags2 {
        let instance = self.instance.handle();
        unsafe { instance.device_format(self.physical, format) }.optimal_tiling_features
    }

    pub fn save_pipeline_cache_in_background(&self) {
        crate::core::pipeline::save_in_background(self.persisted_pipeline_cache());
    }

    pub(crate) fn persisted_pipeline_cache(&self) -> &Arc<PersistentCache> {
        self.pipeline_cache.persisted()
    }

    pub fn save_pipeline_cache(&self) -> Result<()> {
        self.pipeline_cache.save()
    }

    pub fn limits(&self) -> &vk::PhysicalDeviceLimits {
        &self.properties.limits
    }

    pub(crate) fn heap(&self) -> &DescriptorHeap {
        &self.heap
    }

    /// Makes the descriptors of the device those of what `cmd` records next.
    pub fn bind_heap(&self, cmd: vk::CommandBuffer) {
        self.heap.bind(cmd);
    }

    /// Where the shaders of every pipeline find their descriptors.
    pub fn mappings(&self) -> &[vk::DescriptorSetAndBindingMappingEXT<'static>] {
        self.heap.mappings()
    }

    /// Hands bytes to the shaders of the draws and dispatches that follow.
    pub fn push(&self, cmd: vk::CommandBuffer, offset: u32, bytes: &[u8]) {
        let info = vk::PushDataInfoEXT::default()
            .offset(offset)
            .data(vk::HostAddressRangeConstEXT::default().address(bytes));
        unsafe { self.device.cmd_push_data(cmd, &info) };
    }

    pub(crate) fn resolves_msaa_depth(&self) -> bool {
        self.properties
            .depth_resolve_modes
            .contains(vk::ResolveModeFlags::MIN)
    }

    pub fn depth_resolve_mode(&self) -> vk::ResolveModeFlags {
        vk::ResolveModeFlags::MIN
    }

    pub fn ray_tracing(&self) -> Option<&RayTracing> {
        self.ray_tracing.as_ref()
    }

    pub fn sample_count(&self, requested: u32) -> vk::SampleCountFlags {
        if !self.resolves_msaa_depth() {
            return vk::SampleCountFlags::TYPE_1;
        }
        let supported = self.properties.sample_counts;
        [
            (16, vk::SampleCountFlags::TYPE_16),
            (8, vk::SampleCountFlags::TYPE_8),
            (4, vk::SampleCountFlags::TYPE_4),
            (2, vk::SampleCountFlags::TYPE_2),
        ]
        .into_iter()
        .find(|&(count, flag)| count <= requested && supported.contains(flag))
        .map_or(vk::SampleCountFlags::TYPE_1, |(_, flag)| flag)
    }

    pub(crate) fn extensions(&self) -> vk::ExtensionSet {
        self.extensions
    }

    /// What the device was made to do beyond Vulkan 1.0.
    pub(crate) fn features(&self) -> &Arc<Features> {
        &self.features
    }

    pub fn vendor_id(&self) -> u32 {
        self.properties.vendor_id
    }

    pub(crate) fn video(&self) -> Option<&VideoSupport> {
        self.video.as_ref()
    }

    #[cfg(unix)]
    pub fn dmabuf(&self) -> Option<&DmabufSupport> {
        self.interop.dmabuf.as_ref()
    }

    #[cfg(unix)]
    pub fn drm_nodes(&self) -> Option<DrmNodeIds> {
        self.interop.drm_nodes
    }

    #[cfg(unix)]
    pub(crate) fn implicit_modifiers(&self) -> Option<&rikka_implicit_modifier::Resolver> {
        self.interop.dmabuf.as_ref()?;
        self.interop
            .implicit
            .get_or_init(|| {
                let (major, minor) = self.interop.drm_nodes?.render?;
                let node = crate::drm::device_node(major, minor)?;
                rikka_implicit_modifier::Resolver::open(&node)
                    .inspect_err(|error| {
                        tracing::info!("implicit dmabuf modifiers unavailable: {error}");
                    })
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    #[cfg(windows)]
    pub(crate) fn presentation(&self) -> Option<Presentation> {
        self.interop.presentation
    }

    pub fn set_object_name<H: vk::Handle>(&self, handle: H, name: &str) {
        if !self.names_objects {
            return;
        }
        let Ok(name) = CString::new(name) else { return };
        let info = vk::DebugUtilsObjectNameInfoEXT::default()
            .object_type(H::TYPE)
            .object_handle(handle.as_raw())
            .object_name(&name);
        let _ = unsafe { self.device.set_debug_utils_object_name(&info) };
    }

    pub(crate) fn allocate_image(
        &self,
        name: &str,
        image: vk::Image,
        usage: vk::ImageUsageFlags,
    ) -> Result<Allocation> {
        self.memory.allocate_image(name, image, usage)
    }

    pub fn allocate_heap(
        &self,
        name: &str,
        requirements: vk::MemoryRequirements,
    ) -> Result<Allocation> {
        self.memory.allocate_heap(name, requirements)
    }

    pub(crate) fn memory(&self) -> &DeviceMemory {
        &self.memory
    }

    pub fn free(&self, allocation: Allocation) {
        self.memory.free(allocation);
    }

    pub(crate) fn trim_memory(&self) {
        self.memory.trim();
    }

    pub fn report_memory(&self) {
        self.memory.report_usage();
    }

    pub fn memory_budget(&self) -> Option<Vec<HeapBudget>> {
        self.memory.budget()
    }

    pub fn wait_idle(&self) {
        let _graphics = self.graphics.guard();
        let _background = self
            .background
            .as_ref()
            .map(|background| background.queue.guard());
        let _transfer = self
            .transfer
            .as_ref()
            .map(|transfer| transfer.queue.guard());
        let result = unsafe { self.device.device_wait_idle() };
        if let Err(err) = result {
            tracing::error!("vkDeviceWaitIdle failed: {err}");
        }
    }

    pub(crate) fn names_objects(&self) -> bool {
        self.names_objects
    }
}

/// What makes a pipeline read its descriptors from the heap.
fn heap_flags() -> vk::PipelineCreateFlags2CreateInfo<'static> {
    vk::PipelineCreateFlags2CreateInfo::default()
        .flags(vk::PipelineCreateFlags2::DESCRIPTOR_HEAP_EXT)
}

impl Drop for RenderDevice {
    fn drop(&mut self) {
        self.wait_idle();
        unsafe {
            self.pipeline_cache.close();
            ManuallyDrop::take(&mut self.heap).destroy(&self.memory);
            ManuallyDrop::drop(&mut self.memory);
            self.device.destroy_device();
        }
    }
}

impl std::fmt::Debug for RenderDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderDevice").finish_non_exhaustive()
    }
}
