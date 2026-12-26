use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::{Arc, OnceLock};

use ash::vk::{self, Handle as _};
use rikka_nt_graphics::{
    AdapterDescription, ImageDescription, Order, SharedSignal, render_node_of,
};
use rikka_nt_kernel::subsystem::Width;
use rikka_sync::Mutex;
use rikka_syncobj::RenderNode;

use crate::chain::{Chain, chained};
use crate::fences::Fences;
use crate::instance::{current, give, is_known, lacks, names, property};
use crate::memory::Memories;

const HIDDEN: [&CStr; 21] = [
    ash::khr::external_memory_fd::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::khr::external_fence_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::ext::physical_device_drm::NAME,
    ash::ext::display_control::NAME,
    ash::khr::display_swapchain::NAME,
    ash::khr::shared_presentable_image::NAME,
    ash::google::display_timing::NAME,
    ash::ext::device_memory_report::NAME,
    c"VK_AMD_display_native_hdr",
    c"VK_AMD_anti_lag",
    c"VK_EXT_map_memory_placed",
    c"VK_EXT_present_timing",
    c"VK_KHR_present_mode_fifo_latest_ready",
    c"VK_EXT_present_mode_fifo_latest_ready",
    c"VK_NV_acquire_winrt_display",
    c"VK_NV_external_memory_rdma",
    c"VK_NV_low_latency",
    c"VK_NV_present_barrier",
];

const VIDEO: &str = "VK_KHR_video_";

const OWN: [(&CStr, u32, Option<&CStr>); 6] = [
    (ash::ext::full_screen_exclusive::NAME, 4, None),
    (ash::ext::hdr_metadata::NAME, 3, None),
    (
        ash::khr::external_memory_win32::NAME,
        1,
        Some(ash::khr::external_memory_fd::NAME),
    ),
    (
        ash::khr::external_semaphore_win32::NAME,
        1,
        Some(ash::khr::external_semaphore_fd::NAME),
    ),
    (
        ash::khr::external_fence_win32::NAME,
        1,
        Some(ash::khr::external_fence_fd::NAME),
    ),
    (
        ash::khr::win32_keyed_mutex::NAME,
        1,
        Some(ash::khr::external_memory_fd::NAME),
    ),
];

const NEEDED: [&CStr; 13] = [
    ash::khr::bind_memory2::NAME,
    ash::khr::get_memory_requirements2::NAME,
    ash::khr::dedicated_allocation::NAME,
    ash::khr::maintenance1::NAME,
    ash::khr::sampler_ycbcr_conversion::NAME,
    ash::khr::image_format_list::NAME,
    ash::khr::external_memory::NAME,
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::khr::external_fence_fd::NAME,
    ash::ext::queue_family_foreign::NAME,
];

const SHARING: [&CStr; 3] = [
    ash::khr::external_memory_fd::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::khr::timeline_semaphore::NAME,
];

const PLACING: [&CStr; 2] = [
    ash::khr::map_memory2::NAME,
    ash::ext::map_memory_placed::NAME,
];

pub(crate) struct Files {
    pub(crate) memory: ash::khr::external_memory_fd::Device,
    pub(crate) semaphore: ash::khr::external_semaphore_fd::Device,
    pub(crate) fence: ash::khr::external_fence_fd::Device,
}

pub(crate) struct Showing {
    pub(crate) modifiers: ash::ext::image_drm_format_modifier::Device,
    pub(crate) node: RenderNode,
}

pub(crate) struct Placing {
    pub(crate) commands: ash::khr::map_memory2::Device,
    pub(crate) step: u64,
}

pub(crate) struct Device {
    pub(crate) instance: ash::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) raw: ash::Device,
    pub(crate) memory_types: vk::PhysicalDeviceMemoryProperties,
    pub(crate) files: Files,
    pub(crate) placing: Option<Placing>,
    pub(crate) memories: Memories,
    extensions: Vec<CString>,
    submit_more: Option<vk::PFN_vkQueueSubmit2>,
    signal_semaphore: Option<vk::PFN_vkSignalSemaphore>,
    bind_images: Option<vk::PFN_vkBindImageMemory2>,
    pub(crate) fences: Fences,
    pub(crate) images: Mutex<HashMap<vk::Image, ImageDescription>>,
    pub(crate) guests: Mutex<HashMap<vk::Image, vk::DeviceMemory>>,
    pub(crate) shares_signals: bool,
    showing: OnceLock<Option<Showing>>,
}

static DEVICES: Mutex<Option<HashMap<vk::Device, Arc<Device>>>> = Mutex::new(None);
static QUEUES: Mutex<Option<HashMap<vk::Queue, (vk::Device, u32)>>> = Mutex::new(None);

pub(crate) fn known(device: vk::Device) -> Option<Arc<Device>> {
    DEVICES.lock().as_ref()?.get(&device).cloned()
}

pub(crate) fn of_queue(queue: vk::Queue) -> Option<(Arc<Device>, u32)> {
    let (device, family) = *QUEUES.lock().as_ref()?.get(&queue)?;
    Some((known(device)?, family))
}

impl Device {
    pub(crate) fn finds(&self, name: &CStr) -> bool {
        let find = self.instance.fp_v1_0().get_device_proc_addr;
        unsafe { find(self.raw.handle(), name.as_ptr()) }.is_some()
    }

    pub(crate) fn has(&self, extension: &CStr) -> bool {
        self.extensions
            .iter()
            .any(|known| known.as_c_str() == extension)
    }

    pub(crate) unsafe fn submit_more(
        &self,
        queue: vk::Queue,
        count: u32,
        all: *const vk::SubmitInfo2<'_>,
        fence: vk::Fence,
    ) -> vk::Result {
        match self.submit_more {
            Some(submit) => unsafe { submit(queue, count, all, fence) },
            None => vk::Result::ERROR_FEATURE_NOT_PRESENT,
        }
    }

    pub(crate) unsafe fn signal_semaphore(
        &self,
        asked: &vk::SemaphoreSignalInfo<'_>,
    ) -> vk::Result {
        match self.signal_semaphore {
            Some(signal) => unsafe { signal(self.raw.handle(), asked) },
            None => vk::Result::ERROR_FEATURE_NOT_PRESENT,
        }
    }

    pub(crate) fn bind_images(&self, all: &[vk::BindImageMemoryInfo<'_>]) -> vk::Result {
        match self.bind_images {
            Some(bind) => unsafe { bind(self.raw.handle(), all.len() as u32, all.as_ptr()) },
            None => vk::Result::ERROR_FEATURE_NOT_PRESENT,
        }
    }

    pub(crate) fn bring_semaphore(
        &self,
        semaphore: vk::Semaphore,
        shared: &SharedSignal,
    ) -> Result<(), vk::Result> {
        let file = shared.file().map_err(|error| {
            tracing::warn!("failed to get shared semaphore: {error}");
            vk::Result::ERROR_INVALID_EXTERNAL_HANDLE
        })?;
        let information = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD)
            .fd(file.as_raw_fd());
        unsafe { self.files.semaphore.import_semaphore_fd(&information)? };
        let _ = file.into_raw_fd();
        Ok(())
    }

    pub(crate) fn lead(&self) -> Result<(vk::Semaphore, Order), vk::Result> {
        const OF_FILE: vk::ExternalSemaphoreHandleTypeFlags =
            vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD;
        let mut kind =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let mut export = vk::ExportSemaphoreCreateInfo::default().handle_types(OF_FILE);
        let information = vk::SemaphoreCreateInfo::default()
            .push_next(&mut kind)
            .push_next(&mut export);
        let semaphore = unsafe { self.raw.create_semaphore(&information, None)? };
        let request = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(OF_FILE);
        let file = unsafe { self.files.semaphore.get_semaphore_fd(&request) }
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore, None) })?;
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        Ok((semaphore, Order::new(SharedSignal::new(file))))
    }

    pub(crate) fn follow(&self, shared: &SharedSignal) -> Result<vk::Semaphore, vk::Result> {
        let mut kind =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let information = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        let semaphore = unsafe { self.raw.create_semaphore(&information, None)? };
        self.bring_semaphore(semaphore, shared)
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore, None) })?;
        Ok(semaphore)
    }

    pub(crate) fn showing(&self) -> Option<&Showing> {
        self.showing
            .get_or_init(|| {
                let node = render_node_of(&self.instance, self.physical)?;
                let node = RenderNode::open(&node)
                    .inspect_err(|error| tracing::error!("failed to open render node: {error}"))
                    .ok()?;
                Some(Showing {
                    modifiers: ash::ext::image_drm_format_modifier::Device::new(
                        &self.instance,
                        &self.raw,
                    ),
                    node,
                })
            })
            .as_ref()
    }
}

fn of_host(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Vec<vk::ExtensionProperties> {
    unsafe { instance.enumerate_device_extension_properties(physical) }.unwrap_or_default()
}

fn offered(host: &[vk::ExtensionProperties]) -> Vec<vk::ExtensionProperties> {
    let is_narrow = Width::of_process() == Width::Narrow;
    let is_offered = |property: &&vk::ExtensionProperties| {
        let Ok(name) = property.extension_name_as_c_str() else {
            return false;
        };
        let is_video = name.to_bytes().starts_with(VIDEO.as_bytes());
        is_known(property)
            && !HIDDEN.contains(&name)
            && !OWN.iter().any(|(own, ..)| *own == name)
            && !(is_narrow && is_video)
    };
    let mut all: Vec<_> = host.iter().filter(is_offered).copied().collect();
    let own = OWN
        .into_iter()
        .filter(|(_, _, needed)| needed.is_none_or(|needed| !lacks(host, needed)));
    all.extend(own.map(|(name, version, _)| property(name, version)));
    all
}

pub(crate) unsafe extern "C" fn extensions(
    physical: vk::PhysicalDevice,
    layer: *const c_char,
    count: *mut u32,
    to: *mut vk::ExtensionProperties,
) -> vk::Result {
    if !layer.is_null() {
        return vk::Result::ERROR_LAYER_NOT_PRESENT;
    }
    let Some(instance) = current() else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    unsafe { give(&offered(&of_host(&instance, physical)), count, to) }
}

pub(crate) unsafe extern "C" fn layers(
    _physical: vk::PhysicalDevice,
    count: *mut u32,
    to: *mut vk::LayerProperties,
) -> vk::Result {
    unsafe { give(&[], count, to) }
}

pub(crate) unsafe extern "C" fn properties(
    physical: vk::PhysicalDevice,
    to: *mut vk::PhysicalDeviceProperties2<'_>,
) {
    let Some(instance) = current() else {
        return;
    };
    let to = unsafe { &mut *to };
    unsafe { instance.get_physical_device_properties2(physical, to) };
    let identifier: [u8; vk::LUID_SIZE] = {
        let [low, high] = AdapterDescription::IDENTIFIER.map(u32::to_le_bytes);
        let mut bytes = [0; vk::LUID_SIZE];
        bytes[..4].copy_from_slice(&low);
        bytes[4..].copy_from_slice(&high);
        bytes
    };
    let next = to.p_next.cast_const();
    if let Some(found) = unsafe { chained::<vk::PhysicalDeviceIDProperties<'_>>(next) } {
        found.device_luid = identifier;
        found.device_node_mask = 1;
        found.device_luid_valid = vk::TRUE;
    }
    if let Some(found) = unsafe { chained::<vk::PhysicalDeviceVulkan11Properties<'_>>(next) } {
        found.device_luid = identifier;
        found.device_node_mask = 1;
        found.device_luid_valid = vk::TRUE;
    }
}

fn wanted_of<'a>(asked: &[&'a CStr], host: &[vk::ExtensionProperties]) -> Vec<&'a CStr> {
    let mut wanted: Vec<&CStr> = Vec::new();
    let mut add = |name| {
        if !wanted.contains(&name) {
            wanted.push(name);
        }
    };
    for name in asked {
        match OWN.iter().find(|(own, ..)| own == name) {
            Some((_, _, needed)) => needed.iter().for_each(|needed| add(needed)),
            None => add(name),
        }
    }
    let needed: &[&CStr] = if asked.contains(&ash::khr::swapchain::NAME) {
        &NEEDED
    } else {
        &[]
    };
    let there = needed.iter().filter(|name| !lacks(host, name));
    there.for_each(|name| add(name));
    wanted
}

pub(crate) unsafe extern "C" fn create(
    physical: vk::PhysicalDevice,
    information: *const vk::DeviceCreateInfo<'_>,
    _allocator: *const c_void,
    device: *mut vk::Device,
) -> vk::Result {
    let Some(instance) = current() else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let mut information = unsafe { *information };
    let asked = unsafe {
        names(
            information.enabled_extension_count,
            information.pp_enabled_extension_names,
        )
    };
    let host = of_host(&instance, physical);
    let offered = offered(&host);
    if let Some(missing) = asked.iter().find(|name| lacks(&offered, name)) {
        tracing::warn!(?missing, "program asks for an extension there is not");
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    }
    let mut wanted = wanted_of(&asked, &host);
    let mut chain = unsafe { Chain::copy(information.p_next) };
    let is_placed =
        Width::of_process() == Width::Narrow && PLACING.iter().all(|name| !lacks(&host, name));
    if is_placed {
        for name in PLACING {
            if !wanted.contains(&name) {
                wanted.push(name);
            }
        }
        chain.push(
            vk::PhysicalDeviceMapMemoryPlacedFeaturesEXT::default()
                .memory_map_placed(true)
                .memory_unmap_reserve(true),
        );
    }
    let shares = OWN.iter().filter(|(_, _, needed)| needed.is_some());
    if shares.into_iter().any(|(name, ..)| asked.contains(name)) {
        turn_timelines_on(&mut chain);
        for name in SHARING {
            if !wanted.contains(&name) && !lacks(&host, name) {
                wanted.push(name);
            }
        }
    }
    let pointers: Vec<_> = wanted.iter().map(|name| name.as_ptr()).collect();
    information.enabled_extension_count = pointers.len() as u32;
    information.pp_enabled_extension_names = pointers.as_ptr();
    information.p_next = chain.link();
    let raw = match unsafe { instance.create_device(physical, &information, None) } {
        Ok(raw) => raw,
        Err(error) => {
            tracing::warn!("failed to make device of Vulkan: {error}");
            return error;
        }
    };
    let handle = raw.handle();
    let find = |names: [&CStr; 2]| {
        let find = instance.fp_v1_0().get_device_proc_addr;
        names
            .into_iter()
            .find_map(|name| unsafe { find(handle, name.as_ptr()) })
    };
    let made = Device {
        memory_types: unsafe { instance.get_physical_device_memory_properties(physical) },
        files: Files {
            memory: ash::khr::external_memory_fd::Device::new(&instance, &raw),
            semaphore: ash::khr::external_semaphore_fd::Device::new(&instance, &raw),
            fence: ash::khr::external_fence_fd::Device::new(&instance, &raw),
        },
        placing: is_placed.then(|| Placing {
            commands: ash::khr::map_memory2::Device::new(&instance, &raw),
            step: step_of(&instance, physical),
        }),
        memories: Memories::default(),
        extensions: asked.iter().map(|name| (*name).to_owned()).collect(),
        submit_more: find([c"vkQueueSubmit2", c"vkQueueSubmit2KHR"])
            .map(|found| unsafe { std::mem::transmute(found) }),
        signal_semaphore: find([c"vkSignalSemaphore", c"vkSignalSemaphoreKHR"])
            .map(|found| unsafe { std::mem::transmute(found) }),
        bind_images: find([c"vkBindImageMemory2", c"vkBindImageMemory2KHR"])
            .map(|found| unsafe { std::mem::transmute(found) }),
        fences: Fences::default(),
        images: Mutex::default(),
        guests: Mutex::default(),
        shares_signals: asked.contains(&ash::khr::external_semaphore_win32::NAME),
        instance,
        physical,
        raw,
        showing: OnceLock::new(),
    };
    DEVICES
        .lock()
        .get_or_insert_default()
        .insert(handle, Arc::new(made));
    unsafe { *device = handle };
    vk::Result::SUCCESS
}

fn turn_timelines_on(chain: &mut Chain) {
    if let Some(features) = chain.find::<vk::PhysicalDeviceVulkan12Features<'_>>() {
        features.timeline_semaphore = vk::TRUE;
    } else if let Some(features) = chain.find::<vk::PhysicalDeviceTimelineSemaphoreFeatures<'_>>() {
        features.timeline_semaphore = vk::TRUE;
    } else {
        chain.push(vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true));
    }
}

fn step_of(instance: &ash::Instance, physical: vk::PhysicalDevice) -> u64 {
    let mut placed = vk::PhysicalDeviceMapMemoryPlacedPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut placed);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    placed.min_placed_memory_map_alignment.max(1)
}

pub(crate) unsafe extern "C" fn destroy(device: vk::Device, _allocator: *const c_void) {
    if let Some(queues) = QUEUES.lock().as_mut() {
        queues.retain(|_, (known, _)| *known != device);
    }
    let gone = DEVICES
        .lock()
        .as_mut()
        .and_then(|devices| devices.remove(&device));
    if let Some(device) = gone {
        device.fences.destroy(&device.raw);
        unsafe { device.raw.destroy_device(None) };
    }
}

unsafe fn hand_out(device: vk::Device, family: u32, queue: vk::Queue, to: *mut vk::Queue) {
    if !queue.is_null() {
        QUEUES
            .lock()
            .get_or_insert_default()
            .insert(queue, (device, family));
    }
    unsafe { *to = queue };
}

pub(crate) unsafe extern "C" fn queue(
    device: vk::Device,
    family: u32,
    index: u32,
    to: *mut vk::Queue,
) {
    if let Some(known) = known(device) {
        let queue = unsafe { known.raw.get_device_queue(family, index) };
        unsafe { hand_out(device, family, queue, to) };
    }
}

pub(crate) unsafe extern "C" fn queue_of(
    device: vk::Device,
    asked: *const vk::DeviceQueueInfo2<'_>,
    to: *mut vk::Queue,
) {
    if let Some(known) = known(device) {
        let asked = unsafe { &*asked };
        let queue = unsafe { known.raw.get_device_queue2(asked) };
        unsafe { hand_out(device, asked.queue_family_index, queue, to) };
    }
}
