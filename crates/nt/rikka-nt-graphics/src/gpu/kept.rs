use std::ffi::c_void;
use std::sync::OnceLock;

use ash::vk;
use rikka_nt_kernel::subsystem;
use rikka_nt_shader_cache::{ShaderCache, ShaderKey};

use super::binaries::{Opened, PipelineBinaries};
use super::{Device, Error};

type Made = Result<Vec<vk::Pipeline>, (Vec<vk::Pipeline>, vk::Result)>;

pub(crate) trait PipelineInformation: Copy {
    fn next(&mut self) -> &mut *const c_void;

    fn flags(&self) -> vk::PipelineCreateFlags;

    fn create(self, device: &Device) -> Made;

    fn create_from(mut self, device: &Device, binary: &Opened<'_>) -> Made {
        let mut used = binary.information();
        used.next = *self.next();
        *self.next() = std::ptr::from_ref(&used).cast();
        self.create(device)
    }
}

impl PipelineInformation for vk::GraphicsPipelineCreateInfo<'_> {
    fn next(&mut self) -> &mut *const c_void {
        &mut self.p_next
    }

    fn flags(&self) -> vk::PipelineCreateFlags {
        self.flags
    }

    fn create(self, device: &Device) -> Made {
        let cache = vk::PipelineCache::null();
        unsafe { device.raw.create_graphics_pipelines(cache, &[self], None) }
    }
}

impl PipelineInformation for vk::ComputePipelineCreateInfo<'_> {
    fn next(&mut self) -> &mut *const c_void {
        &mut self.p_next
    }

    fn flags(&self) -> vk::PipelineCreateFlags {
        self.flags
    }

    fn create(self, device: &Device) -> Made {
        let cache = vk::PipelineCache::null();
        unsafe { device.raw.create_compute_pipelines(cache, &[self], None) }
    }
}

impl PipelineInformation for vk::RayTracingPipelineCreateInfoKHR<'_> {
    fn next(&mut self) -> &mut *const c_void {
        &mut self.p_next
    }

    fn flags(&self) -> vk::PipelineCreateFlags {
        self.flags
    }

    fn create(self, device: &Device) -> Made {
        let Some(rays) = &device.rays else {
            return Err((Vec::new(), vk::Result::ERROR_FEATURE_NOT_PRESENT));
        };
        let (at_once, cache) = (vk::DeferredOperationKHR::null(), vk::PipelineCache::null());
        unsafe {
            rays.pipelines
                .create_ray_tracing_pipelines(at_once, cache, &[self], None)
        }
    }
}

impl Device {
    pub(crate) fn kept_shaders(&self) -> Option<&'static ShaderCache> {
        static KEPT: OnceLock<Option<ShaderCache>> = OnceLock::new();
        KEPT.get_or_init(|| self.open_kept()).as_ref()
    }

    pub(crate) fn restored<T>(
        &self,
        key: ShaderKey,
        restore: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let kept = self.kept_shaders()?;
        let restored = restore(&kept.find(key)?);
        if restored.is_none() {
            tracing::debug!(?key, "kept shader is of no use");
            kept.forget(key);
        }
        restored
    }

    fn open_kept(&self) -> Option<ShaderCache> {
        const FOLDER: &str = "shaders";
        let descriptors = &self.descriptors;
        let layout = format!("{:?} {}", descriptors.offsets, descriptors.set_len);
        let driver = match &self.binaries {
            Some(binaries) => binaries
                .driver_key()
                .inspect_err(|error| tracing::warn!("driver does not name its shaders: {error}"))
                .ok()?,
            None => self.gpu.shader_binaries().to_vec(),
        };
        let driver = [driver, layout.into_bytes()].concat();
        let folder = subsystem::cache_folder().join(FOLDER);
        ShaderCache::open(&folder, &driver, &subsystem::program_name())
            .inspect_err(|error| tracing::warn!("{error}"))
            .ok()
    }

    pub(crate) fn pipeline(
        &self,
        information: impl PipelineInformation,
    ) -> Result<vk::Pipeline, Error> {
        let made = match (&self.binaries, self.kept_shaders()) {
            (Some(binaries), Some(kept)) => self.pipeline_through(binaries, kept, information),
            _ => information.create(self),
        };
        Ok(made.map_err(|(_, error)| error)?[0])
    }

    fn pipeline_through(
        &self,
        binaries: &PipelineBinaries,
        kept: &ShaderCache,
        information: impl PipelineInformation,
    ) -> Made {
        let Ok(key) = binaries.key_of((&raw const information).cast()) else {
            return information.create(self);
        };
        let key = ShaderKey::of(&key);
        let restored = self.restored(key, |binary| {
            information
                .create_from(self, &binaries.open(binary)?)
                .inspect_err(|(_, error)| tracing::debug!("driver refuses kept pipeline: {error}"))
                .ok()
        });
        if let Some(restored) = restored {
            return Ok(restored);
        }
        let mut captured = information;
        let flags = u64::from(information.flags().as_raw()) | super::binaries::CAPTURES;
        let mut flags = vk::PipelineCreateFlags2CreateInfoKHR::default()
            .flags(vk::PipelineCreateFlags2KHR::from_raw(flags));
        flags.p_next = *captured.next();
        *captured.next() = std::ptr::from_ref(&flags).cast();
        let made = captured.create(self)?;
        match binaries.capture(made[0]) {
            Ok(binary) => _ = kept.keep(key, &binary),
            Err(error) => tracing::warn!("failed to read made pipeline: {error}"),
        }
        Ok(made)
    }
}
