use std::ffi::{CStr, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ash::{khr, vk};
use rikka_nt_video::Profile;
use rikka_sync::Mutex;

use super::codec::{Codec, VP9_DECODING};
use crate::gpu::{Device, Error, Gpu};

pub(crate) struct Engine {
    pub(super) queue: khr::video_queue::DeviceFn,
    pub(super) decode: khr::video_decode_queue::DeviceFn,
    queries: khr::video_queue::InstanceFn,
    pub(super) family: u32,
    pub(super) families: Vec<u32>,
    raw: Mutex<vk::Queue>,
    pub(super) timeline: vk::Semaphore,
    submitted: AtomicU64,
    limits: [OnceLock<Option<Limits>>; 7],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) most: vk::Extent2D,
    pub(super) step: vk::Extent2D,
    pub(super) len_step: u64,
    pub(super) slots: u32,
    pub(super) references: u32,
    pub(super) header: vk::ExtensionProperties,
    pub(super) is_distinct: bool,
}

#[repr(C)]
pub(crate) struct Vp9Feature {
    kind: vk::StructureType,
    pub(crate) next: *mut c_void,
    is_on: vk::Bool32,
}

impl Vp9Feature {
    pub(crate) fn new() -> Self {
        const KIND: i32 = 1_000_514_000;
        Self {
            kind: vk::StructureType::from_raw(KIND),
            next: std::ptr::null_mut(),
            is_on: vk::TRUE,
        }
    }
}

pub(crate) fn find(
    gpu: &Gpu,
    families: &[vk::QueueFamilyProperties],
) -> Option<(u32, Vec<&'static CStr>)> {
    const NEEDED: [&CStr; 2] = [khr::video_queue::NAME, khr::video_decode_queue::NAME];
    const CODECS: [&CStr; 4] = [
        khr::video_decode_h264::NAME,
        khr::video_decode_h265::NAME,
        khr::video_decode_av1::NAME,
        VP9_DECODING,
    ];
    let family = families.iter().position(|family| {
        family
            .queue_flags
            .contains(vk::QueueFlags::VIDEO_DECODE_KHR)
    })?;
    let mut names = Vec::from(NEEDED);
    if !names.iter().all(|name| gpu.has_extension(name)) {
        return None;
    }
    names.extend(CODECS.into_iter().filter(|name| gpu.has_extension(name)));
    (names.len() > NEEDED.len()).then_some((family as u32, names))
}

impl Engine {
    pub(crate) fn new(
        gpu: &Gpu,
        raw: &ash::Device,
        family: u32,
        others: &[u32],
        timeline: vk::Semaphore,
    ) -> Self {
        let instance = &gpu.instance;
        let load = |name: &CStr| unsafe {
            std::mem::transmute(instance.get_device_proc_addr(raw.handle(), name.as_ptr()))
        };
        let find = gpu.entry().static_fn().get_instance_proc_addr;
        let mut families = others.to_vec();
        families.push(family);
        Self {
            queue: khr::video_queue::DeviceFn::load(load),
            decode: khr::video_decode_queue::DeviceFn::load(load),
            queries: khr::video_queue::InstanceFn::load(|name| unsafe {
                std::mem::transmute(find(instance.handle(), name.as_ptr()))
            }),
            family,
            families,
            raw: Mutex::new(unsafe { raw.get_device_queue(family, 0) }),
            timeline,
            submitted: AtomicU64::new(0),
            limits: std::array::from_fn(|_| OnceLock::new()),
        }
    }

    pub(crate) fn limits(&self, gpu: &Gpu, profile: Profile, is_deep: bool) -> Option<Limits> {
        let codec = Codec::new(profile, is_deep);
        let index = codec.index();
        *self.limits[index].get_or_init(|| {
            let is_there = gpu.has_extension(codec.extension());
            let limits = is_there.then(|| self.query(gpu, codec)).flatten();
            tracing::debug!(?codec, ?limits, "video decoding");
            limits
        })
    }

    fn query(&self, gpu: &Gpu, codec: Codec) -> Option<Limits> {
        let mut found = codec.with_capabilities(|next| {
            let mut decoding = vk::VideoDecodeCapabilitiesKHR {
                p_next: next,
                ..vk::VideoDecodeCapabilitiesKHR::default()
            };
            let mut found = vk::VideoCapabilitiesKHR {
                p_next: (&raw mut decoding).cast(),
                ..vk::VideoCapabilitiesKHR::default()
            };
            let answer = codec.with_profile(|profile| unsafe {
                (self.queries.get_physical_device_video_capabilities_khr)(
                    gpu.physical,
                    profile,
                    &mut found,
                )
            });
            (answer == vk::Result::SUCCESS).then_some((found, decoding.flags))
        })?;
        found.0.p_next = std::ptr::null_mut();
        let (found, flags) = found;
        Some(Limits {
            most: found.max_coded_extent,
            step: found.picture_access_granularity,
            len_step: found.min_bitstream_buffer_size_alignment.max(1),
            slots: found.max_dpb_slots,
            references: found.max_active_reference_pictures,
            header: found.std_header_version,
            is_distinct: flags.contains(vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_DISTINCT),
        })
    }

    pub(super) fn submit(
        &self,
        device: &Device,
        commands: vk::CommandBuffer,
        waits: &[vk::SemaphoreSubmitInfo<'_>],
    ) -> Result<u64, Error> {
        let queue = self.raw.lock();
        let count = self.submitted.load(Ordering::Relaxed) + 1;
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let signals = [vk::SemaphoreSubmitInfo::default()
            .semaphore(self.timeline)
            .value(count)
            .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let submission = vk::SubmitInfo2::default()
            .wait_semaphore_infos(waits)
            .command_buffer_infos(&buffers)
            .signal_semaphore_infos(&signals);
        unsafe {
            device
                .raw
                .queue_submit2(*queue, &[submission], vk::Fence::null())?;
        }
        self.submitted.store(count, Ordering::Release);
        Ok(count)
    }
}
