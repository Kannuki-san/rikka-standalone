use std::ffi::c_void;
use std::mem::transmute;
use std::ptr::{from_ref, null};
use std::sync::Arc;

use libloading::Library;

use crate::{DeviceCommands, Result, vk};

/// A device with every command for it, its queues and command buffers.
///
/// Clones stand for the same device; nothing is destroyed by dropping one.
#[derive(Clone)]
pub struct Device {
    pub(crate) handle: vk::Device,
    pub(crate) commands: Arc<DeviceCommands>,
    pub(crate) library: Option<Arc<Library>>,
}

impl Device {
    /// The device of a handle, with commands `find` knows.
    ///
    /// # Safety
    ///
    /// The device must exist, `find` must know its commands, and the driver
    /// must stay loaded for as long as a clone is used.
    #[must_use]
    pub unsafe fn from_raw(handle: vk::Device, find: vk::PFN_vkGetDeviceProcAddr) -> Self {
        let commands = DeviceCommands::load(|name| {
            let found = unsafe { find(handle, name.as_ptr()) };
            unsafe { transmute::<vk::PFN_vkVoidFunction, *const c_void>(found) }
        });
        Self {
            handle,
            commands: Arc::new(commands),
            library: None,
        }
    }

    /// The same device, called through other commands.
    #[must_use]
    pub fn with_commands(&self, commands: DeviceCommands) -> Self {
        Self {
            commands: Arc::new(commands),
            ..self.clone()
        }
    }

    #[must_use]
    pub const fn handle(&self) -> vk::Device {
        self.handle
    }

    #[must_use]
    pub fn commands(&self) -> &DeviceCommands {
        &self.commands
    }

    /// The index of the next image, and whether the swapchain no longer fits
    /// its surface well.
    pub unsafe fn acquire_next_image2(
        &self,
        acquire_info: &vk::AcquireNextImageInfoKHR<'_>,
    ) -> Result<(u32, bool)> {
        let mut index = 0;
        let result = unsafe {
            (self.commands.acquire_next_image2)(self.handle, acquire_info, &raw mut index)
        };
        match result {
            vk::Result::SUBOPTIMAL_KHR => Ok((index, true)),
            result => result.ok().map(|()| (index, false)),
        }
    }

    /// Whether the swapchain no longer fits its surface well.
    pub unsafe fn queue_present(
        &self,
        queue: vk::Queue,
        present_info: &vk::PresentInfoKHR<'_>,
    ) -> Result<bool> {
        match unsafe { (self.commands.queue_present)(queue, present_info) } {
            vk::Result::SUBOPTIMAL_KHR => Ok(true),
            result => result.ok().map(|()| false),
        }
    }

    /// Whether a fence is signalled.
    pub unsafe fn get_fence_status(&self, fence: vk::Fence) -> Result<bool> {
        match unsafe { (self.commands.get_fence_status)(self.handle, fence) } {
            vk::Result::NOT_READY => Ok(false),
            result => result.ok().map(|()| true),
        }
    }

    /// Reads one `T` for each query from `first_query` on.
    pub unsafe fn get_query_pool_results<T: Copy>(
        &self,
        query_pool: vk::QueryPool,
        first_query: u32,
        results: &mut [T],
        flags: vk::QueryResultFlags,
    ) -> Result<()> {
        unsafe {
            (self.commands.get_query_pool_results)(
                self.handle,
                query_pool,
                first_query,
                results.len() as u32,
                size_of_val(results),
                results.as_mut_ptr().cast(),
                size_of::<T>() as u64,
                flags,
            )
        }
        .ok()
    }

    pub unsafe fn create_graphics_pipeline(
        &self,
        cache: vk::PipelineCache,
        create_info: &vk::GraphicsPipelineCreateInfo<'_>,
    ) -> Result<vk::Pipeline> {
        let mut pipeline = vk::Pipeline::null();
        let create = self.commands.create_graphics_pipelines;
        let info = from_ref(create_info);
        unsafe { create(self.handle, cache, 1, info, null(), &raw mut pipeline) }
            .ok()
            .map(|()| pipeline)
    }

    pub unsafe fn create_compute_pipeline(
        &self,
        cache: vk::PipelineCache,
        create_info: &vk::ComputePipelineCreateInfo<'_>,
    ) -> Result<vk::Pipeline> {
        let mut pipeline = vk::Pipeline::null();
        let create = self.commands.create_compute_pipelines;
        let info = from_ref(create_info);
        unsafe { create(self.handle, cache, 1, info, null(), &raw mut pipeline) }
            .ok()
            .map(|()| pipeline)
    }

    pub unsafe fn create_ray_tracing_pipeline(
        &self,
        cache: vk::PipelineCache,
        create_info: &vk::RayTracingPipelineCreateInfoKHR<'_>,
    ) -> Result<vk::Pipeline> {
        let mut pipeline = vk::Pipeline::null();
        let create = self.commands.create_ray_tracing_pipelines;
        let operation = vk::DeferredOperationKHR::null();
        let info = from_ref(create_info);
        unsafe {
            create(
                self.handle,
                operation,
                cache,
                1,
                info,
                null(),
                &raw mut pipeline,
            )
        }
        .ok()
        .map(|()| pipeline)
    }

    /// Makes shader objects that are used together. Those made before one
    /// failed come back with the failure and are the caller's to destroy.
    pub unsafe fn create_shaders(
        &self,
        create_infos: &[vk::ShaderCreateInfoEXT<'_>],
    ) -> Result<Vec<vk::ShaderEXT>, (Vec<vk::ShaderEXT>, vk::Result)> {
        let mut shaders = vec![vk::ShaderEXT::null(); create_infos.len()];
        let result = unsafe {
            (self.commands.create_shaders)(
                self.handle,
                create_infos.len() as u32,
                create_infos.as_ptr(),
                null(),
                shaders.as_mut_ptr(),
            )
        };
        match result.ok() {
            Ok(()) => Ok(shaders),
            Err(error) => {
                shaders.retain(|shader| !shader.is_null());
                Err((shaders, error))
            }
        }
    }

    /// Builds acceleration structures, each with one range per geometry.
    pub unsafe fn cmd_build_acceleration_structures(
        &self,
        command_buffer: vk::CommandBuffer,
        infos: &[vk::AccelerationStructureBuildGeometryInfoKHR<'_>],
        ranges: &[&[vk::AccelerationStructureBuildRangeInfoKHR]],
    ) {
        assert!(infos.len() == ranges.len());
        for (info, ranges) in infos.iter().zip(ranges) {
            assert!(info.geometry_count as usize == ranges.len());
        }
        let ranges: Vec<_> = ranges.iter().map(|ranges| ranges.as_ptr()).collect();
        unsafe {
            (self.commands.cmd_build_acceleration_structures)(
                command_buffer,
                infos.len() as u32,
                infos.as_ptr(),
                ranges.as_ptr(),
            )
        };
    }
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Device").field(&self.handle).finish()
    }
}
