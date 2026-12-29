use core::ffi::{c_char, c_void};

use rikka_gpu::QueueLock;
use rikka_gpu::VideoDeviceHandles;
use rikka_gpu::core::caps::Features;
use rikka_vulkan::vk;

use crate::error::{Error, Result, check};
use crate::ffi::vulkan::{AVVulkanDeviceContext, AVVulkanDeviceQueueFamily};
use rikka_ffmpeg::BufferRef;
use rikka_ffmpeg::avutil::{self, AVHWDeviceContext};

struct FeatureChain {
    core: Features,
    video_maintenance1: vk::PhysicalDeviceVideoMaintenance1FeaturesKHR<'static>,
}

struct HwOpaque {
    lock: QueueLock,
    instance_extension_ptrs: Vec<*const c_char>,
    device_extension_ptrs: Vec<*const c_char>,
    features: *mut FeatureChain,
    _device: std::sync::Arc<dyn std::any::Any + Send + Sync>,
}

impl Drop for HwOpaque {
    fn drop(&mut self) {
        drop(unsafe { Box::from_raw(self.features) });
    }
}

pub struct HwDevice {
    buffer: BufferRef,
    handles: VideoDeviceHandles,
}

impl HwDevice {
    pub fn new(handles: &VideoDeviceHandles) -> Result<Self> {
        let buffer = BufferRef::from_raw(
            unsafe { avutil::av_hwdevice_ctx_alloc(avutil::AV_HWDEVICE_TYPE_VULKAN) },
            "av_hwdevice_ctx_alloc",
        )
        .map_err(|_| {
            Error::Unsupported(
                "FFmpeg was built without Vulkan support (av_hwdevice_ctx_alloc failed)".into(),
            )
        })?;

        let features = Box::into_raw(Box::new(FeatureChain {
            core: Features::clone(&handles.features.core),
            video_maintenance1: vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default()
                .video_maintenance1(true),
        }));
        let kept = unsafe { &mut *features };
        let mut enabled = kept.core.chained();
        if handles.features.video_maintenance1 {
            enabled = enabled.push_next(&mut kept.video_maintenance1);
        }

        let opaque = Box::new(HwOpaque {
            lock: handles.queue_lock.clone(),
            instance_extension_ptrs: handles.instance_extensions.names(),
            device_extension_ptrs: handles.device_extensions.names(),
            features,
            _device: handles.keepalive(),
        });

        unsafe {
            let device_ctx = (*buffer.as_ptr()).data.cast::<AVHWDeviceContext>();
            let vk_ctx = (*device_ctx).hwctx.cast::<AVVulkanDeviceContext>();

            (*vk_ctx).get_proc_addr = handles.entry.find();
            (*vk_ctx).inst = handles.instance.handle();
            (*vk_ctx).phys_dev = handles.physical_device;
            (*vk_ctx).act_dev = handles.device.handle();
            (*vk_ctx).device_features = enabled;
            (*vk_ctx).enabled_inst_extensions = opaque.instance_extension_ptrs.as_ptr();
            (*vk_ctx).nb_enabled_inst_extensions = opaque.instance_extension_ptrs.len() as i32;
            (*vk_ctx).enabled_dev_extensions = opaque.device_extension_ptrs.as_ptr();
            (*vk_ctx).nb_enabled_dev_extensions = opaque.device_extension_ptrs.len() as i32;

            for (slot, family) in (*vk_ctx).qf.iter_mut().zip(handles.queue_families.iter()) {
                *slot = AVVulkanDeviceQueueFamily {
                    idx: family.index as i32,
                    num: 1,
                    flags: family.flags,
                    video_caps: family.video_ops,
                };
            }
            (*vk_ctx).nb_qf = handles.queue_families.len().min(64) as i32;

            (*vk_ctx).lock_queue = Some(lock_queue);
            (*vk_ctx).unlock_queue = Some(unlock_queue);

            (*device_ctx).user_opaque = Box::into_raw(opaque).cast::<c_void>();
            (*device_ctx).free = Some(free_device);
        }

        let result = unsafe { avutil::av_hwdevice_ctx_init(buffer.as_ptr()) };
        check("av_hwdevice_ctx_init", result)?;

        Ok(Self {
            buffer,
            handles: handles.clone(),
        })
    }

    pub fn new_ref(&self) -> Result<BufferRef> {
        Ok(self.buffer.share()?)
    }

    #[must_use]
    pub fn handles(&self) -> &VideoDeviceHandles {
        &self.handles
    }
}

unsafe extern "C" fn lock_queue(ctx: *mut AVHWDeviceContext, _family: u32, _index: u32) {
    let opaque = unsafe { &*(*ctx).user_opaque.cast::<HwOpaque>() };
    opaque.lock.lock();
}

unsafe extern "C" fn unlock_queue(ctx: *mut AVHWDeviceContext, _family: u32, _index: u32) {
    let opaque = unsafe { &*(*ctx).user_opaque.cast::<HwOpaque>() };
    unsafe { opaque.lock.unlock() };
}

unsafe extern "C" fn free_device(ctx: *mut AVHWDeviceContext) {
    drop(unsafe { Box::from_raw((*ctx).user_opaque.cast::<HwOpaque>()) });
}

impl std::fmt::Debug for HwDevice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("HwDevice").finish_non_exhaustive()
    }
}
