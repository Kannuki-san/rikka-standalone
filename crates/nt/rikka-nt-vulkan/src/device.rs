use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::sync::{Arc, OnceLock};

use rikka_nt_graphics::{
    AdapterDescription, ImageDescription, Order, SharedSignal, render_node_of,
};
use rikka_nt_kernel::subsystem::Width;
use rikka_sync::Mutex;
use rikka_syncobj::RenderNode;
use rikka_vulkan::vk;

use crate::chain::{Chain, chained};
use crate::fences::Fences;
use crate::instance::{current, give, is_known, lacks, names, property};
use crate::memory::Memories;

const HIDDEN: [&CStr; 22] = [
    vk::Extension::KhrExternalMemoryFd.name(),
    vk::Extension::KhrExternalSemaphoreFd.name(),
    c"VK_EXT_external_semaphore_drm_syncobj",
    vk::Extension::KhrExternalFenceFd.name(),
    vk::Extension::ExtExternalMemoryDmaBuf.name(),
    vk::Extension::ExtImageDrmFormatModifier.name(),
    vk::Extension::ExtPhysicalDeviceDrm.name(),
    c"VK_EXT_display_control",
    c"VK_KHR_display_swapchain",
    vk::Extension::KhrSharedPresentableImage.name(),
    c"VK_GOOGLE_display_timing",
    c"VK_EXT_device_memory_report",
    c"VK_AMD_display_native_hdr",
    c"VK_AMD_anti_lag",
    vk::Extension::ExtMapMemoryPlaced.name(),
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
    (vk::Extension::ExtFullScreenExclusive.name(), 4, None),
    (vk::Extension::ExtHdrMetadata.name(), 3, None),
    (
        vk::Extension::KhrExternalMemoryWin32.name(),
        1,
        Some(vk::Extension::KhrExternalMemoryFd.name()),
    ),
    (
        vk::Extension::KhrExternalSemaphoreWin32.name(),
        1,
        Some(vk::Extension::KhrExternalSemaphoreFd.name()),
    ),
    (
        vk::Extension::KhrExternalFenceWin32.name(),
        1,
        Some(vk::Extension::KhrExternalFenceFd.name()),
    ),
    (
        vk::Extension::KhrWin32KeyedMutex.name(),
        1,
        Some(vk::Extension::KhrExternalMemoryFd.name()),
    ),
];

const NEEDED: [&CStr; 13] = [
    c"VK_KHR_bind_memory2",
    c"VK_KHR_get_memory_requirements2",
    c"VK_KHR_dedicated_allocation",
    c"VK_KHR_maintenance1",
    c"VK_KHR_sampler_ycbcr_conversion",
    c"VK_KHR_image_format_list",
    c"VK_KHR_external_memory",
    vk::Extension::KhrExternalMemoryFd.name(),
    vk::Extension::ExtExternalMemoryDmaBuf.name(),
    vk::Extension::ExtImageDrmFormatModifier.name(),
    vk::Extension::KhrExternalSemaphoreFd.name(),
    vk::Extension::KhrExternalFenceFd.name(),
    vk::Extension::ExtQueueFamilyForeign.name(),
];

const SHARING: [&CStr; 3] = [
    vk::Extension::KhrExternalMemoryFd.name(),
    vk::Extension::KhrExternalSemaphoreFd.name(),
    c"VK_KHR_timeline_semaphore",
];

const PLACING: [&CStr; 2] = [
    c"VK_KHR_map_memory2",
    vk::Extension::ExtMapMemoryPlaced.name(),
];

pub(crate) struct Showing {
    pub(crate) node: RenderNode,
}

pub(crate) struct Device {
    pub(crate) instance: rikka_vulkan::Instance,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) raw: rikka_vulkan::Device,
    pub(crate) replaced: rikka_vulkan::Replaced,
    pub(crate) memory_types: vk::PhysicalDeviceMemoryProperties,
    pub(crate) placing_step: Option<u64>,
    pub(crate) memories: Memories,
    extensions: Vec<CString>,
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
        let find = self.instance.commands().get_device_proc_addr;
        unsafe { find(self.raw.handle(), name.as_ptr()) }.is_some()
    }

    pub(crate) fn has(&self, extension: &CStr) -> bool {
        self.extensions
            .iter()
            .any(|known| known.as_c_str() == extension)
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
        unsafe { self.raw.import_semaphore_fd(&information)? };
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
        let semaphore = unsafe { self.raw.create_semaphore(&information)? };
        let request = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(semaphore)
            .handle_type(OF_FILE);
        let file = unsafe { self.raw.get_semaphore_fd(&request) }
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore) })?;
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        Ok((semaphore, Order::new(SharedSignal::new(file))))
    }

    pub(crate) fn follow(&self, shared: &SharedSignal) -> Result<vk::Semaphore, vk::Result> {
        let mut kind =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let information = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        let semaphore = unsafe { self.raw.create_semaphore(&information)? };
        self.bring_semaphore(semaphore, shared)
            .inspect_err(|_| unsafe { self.raw.destroy_semaphore(semaphore) })?;
        Ok(semaphore)
    }

    pub(crate) fn showing(&self) -> Option<&Showing> {
        self.showing
            .get_or_init(|| {
                let node = render_node_of(&self.instance, self.physical)?;
                let node = RenderNode::open(&node)
                    .inspect_err(|error| tracing::error!("failed to open render node: {error}"))
                    .ok()?;
                Some(Showing { node })
            })
            .as_ref()
    }
}

fn of_host(
    instance: &rikka_vulkan::Instance,
    physical: vk::PhysicalDevice,
) -> Vec<vk::ExtensionProperties> {
    unsafe { instance.enumerate_device_extension_properties(physical, None) }.unwrap_or_default()
}

fn offered(host: &[vk::ExtensionProperties]) -> Vec<vk::ExtensionProperties> {
    let is_narrow = Width::of_process() == Width::Narrow;
    let is_offered = |property: &&vk::ExtensionProperties| {
        let name = property.extension_name();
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
    let identifier: [u8; vk::LUID_SIZE as usize] = {
        let [low, high] = AdapterDescription::IDENTIFIER.map(u32::to_le_bytes);
        let mut bytes = [0; vk::LUID_SIZE as usize];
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
    let needed: &[&CStr] = if asked.contains(&vk::Extension::KhrSwapchain.name()) {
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
    let raw = match unsafe { instance.create_device(physical, &information) } {
        Ok(raw) => raw,
        Err(error) => {
            tracing::warn!("failed to make device of Vulkan: {error}");
            return error;
        }
    };
    let handle = raw.handle();
    let made = Device {
        replaced: unsafe { instance.replaced(handle) },
        memory_types: unsafe { instance.device_memory(physical) },
        placing_step: is_placed.then(|| step_of(&instance, physical)),
        memories: Memories::default(),
        extensions: asked.iter().map(|name| (*name).to_owned()).collect(),
        fences: Fences::default(),
        images: Mutex::default(),
        guests: Mutex::default(),
        shares_signals: asked.contains(&vk::Extension::KhrExternalSemaphoreWin32.name()),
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

fn step_of(instance: &rikka_vulkan::Instance, physical: vk::PhysicalDevice) -> u64 {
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
        unsafe { device.raw.destroy_device() };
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
