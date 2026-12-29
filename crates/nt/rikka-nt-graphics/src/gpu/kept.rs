use std::ffi::c_void;
use std::sync::OnceLock;

use rikka_nt_kernel::subsystem;
use rikka_nt_shader_cache::{ShaderCache, ShaderKey};
use rikka_vulkan::vk;

use super::binaries::{Opened, PipelineBinaries};
use super::{Device, Error};

type Made = Result<vk::Pipeline, vk::Result>;

pub(crate) trait PipelineInformation: Copy {
    fn next(&mut self) -> &mut *const c_void;

    fn flags(&self) -> vk::PipelineCreateFlags;

    fn create(self, device: &Device) -> Made;

    fn create_from(mut self, device: &Device, binary: &Opened<'_>) -> Made {
        let mut used = binary.information();
        used.p_next = *self.next();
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
        unsafe { device.raw.create_graphics_pipeline(cache, &self) }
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
        unsafe { device.raw.create_compute_pipeline(cache, &self) }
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
        if !device.abilities.has_rays {
            return Err(vk::Result::ERROR_FEATURE_NOT_PRESENT);
        }
        let cache = vk::PipelineCache::null();
        unsafe { device.raw.create_ray_tracing_pipeline(cache, &self) }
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
        let layout = self.heaps.slots.name();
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
            _ => flagged(information, HEAPS, |information| information.create(self)),
        };
        Ok(made?)
    }

    fn pipeline_through(
        &self,
        binaries: &PipelineBinaries,
        kept: &ShaderCache,
        information: impl PipelineInformation,
    ) -> Made {
        let key = flagged(information, HEAPS, |information| {
            binaries.key_of((&raw const information).cast())
        });
        let Ok(key) = key else {
            return flagged(information, HEAPS, |information| information.create(self));
        };
        let key = ShaderKey::of(&key);
        let restored = self.restored(key, |binary| {
            let binary = binaries.open(binary)?;
            flagged(information, HEAPS, |information| {
                information.create_from(self, &binary)
            })
            .inspect_err(|error| tracing::debug!("driver refuses kept pipeline: {error}"))
            .ok()
        });
        if let Some(restored) = restored {
            return Ok(restored);
        }
        let captures = HEAPS | vk::PipelineCreateFlags2::CAPTURE_DATA_KHR;
        let made = flagged(information, captures, |information| {
            information.create(self)
        })?;
        match binaries.capture(made) {
            Ok(binary) => _ = kept.keep(key, &binary),
            Err(error) => tracing::warn!("failed to read made pipeline: {error}"),
        }
        Ok(made)
    }
}

const HEAPS: vk::PipelineCreateFlags2 = vk::PipelineCreateFlags2::DESCRIPTOR_HEAP_EXT;

fn flagged<T: PipelineInformation, R>(
    mut information: T,
    more_flags: vk::PipelineCreateFlags2,
    make: impl FnOnce(T) -> R,
) -> R {
    let own = vk::PipelineCreateFlags2::from_raw(information.flags().as_raw().into());
    let mut flags = vk::PipelineCreateFlags2CreateInfo::default().flags(own | more_flags);
    flags.p_next = *information.next();
    *information.next() = std::ptr::from_ref(&flags).cast();
    make(information)
}
