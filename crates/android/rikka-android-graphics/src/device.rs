use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use ash::vk::{self, Handle as _};
use rikka_sync::RwLock;

use crate::commands::{find, loaded};
use crate::instance::{current, device_extensions, list, names};
use crate::signals::Signals;
use crate::textures::{Missing, Textures, WithoutTextures, missing};

const NATIVE_BUFFER: &CStr = c"VK_ANDROID_native_buffer";
const NATIVE_BUFFER_VERSION: u32 = 11;
const HARDWARE_BUFFER: &CStr = c"VK_ANDROID_external_memory_android_hardware_buffer";
const HARDWARE_BUFFER_VERSION: u32 = 5;

const NEEDED: [&CStr; 6] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::khr::external_semaphore_fd::NAME,
    ash::khr::external_fence_fd::NAME,
    ash::ext::queue_family_foreign::NAME,
];

pub(crate) struct Device {
    pub(crate) handle: vk::Device,
    pub(crate) fns: ash::Device,
    pub(crate) memory_fd: ash::khr::external_memory_fd::DeviceFn,
    pub(crate) semaphore_fd: ash::khr::external_semaphore_fd::DeviceFn,
    pub(crate) fence_fd: ash::khr::external_fence_fd::DeviceFn,
    pub(crate) signals: Signals,
    pub(crate) textures: Option<Textures>,
}

static DEVICES: RwLock<Option<HashMap<u64, Arc<Device>>>> = RwLock::new(None);
static QUEUES: RwLock<Option<HashMap<u64, (u64, u32)>>> = RwLock::new(None);

pub(crate) fn device(handle: vk::Device) -> Option<Arc<Device>> {
    DEVICES.read().as_ref()?.get(&handle.as_raw()).cloned()
}

pub(crate) fn device_of(queue: vk::Queue) -> Option<(Arc<Device>, u32)> {
    let (handle, family) = *QUEUES.read().as_ref()?.get(&queue.as_raw())?;
    Some((device(vk::Device::from_raw(handle))?, family))
}

fn is_hidden(name: &CStr) -> bool {
    const PARTS: [&str; 5] = ["swapchain", "present", "display", "win32", "full_screen"];
    let name = name.to_string_lossy();
    PARTS.iter().any(|part| name.contains(part))
}

fn named(name: &CStr, version: u32) -> vk::ExtensionProperties {
    let mut extension = vk::ExtensionProperties::default().spec_version(version);
    for (place, byte) in extension.extension_name.iter_mut().zip(name.to_bytes()) {
        *place = *byte as c_char;
    }
    extension
}

pub(crate) unsafe extern "system" fn extensions(
    physical: vk::PhysicalDevice,
    layer: *const c_char,
    count: *mut u32,
    out: *mut vk::ExtensionProperties,
) -> vk::Result {
    if !layer.is_null() {
        return unsafe { list(&[], count, out) };
    }
    let mut all = device_extensions(physical);
    let has = |name: &CStr| {
        all.iter().any(|known| {
            known
                .extension_name_as_c_str()
                .is_ok_and(|known| known == name)
        })
    };
    let can_share = NEEDED.iter().all(|name| has(name));
    all.retain(|known| {
        known
            .extension_name_as_c_str()
            .is_ok_and(|name| !is_hidden(name))
    });
    if can_share {
        all.push(named(NATIVE_BUFFER, NATIVE_BUFFER_VERSION));
        all.push(named(HARDWARE_BUFFER, HARDWARE_BUFFER_VERSION));
    }
    unsafe { list(&all, count, out) }
}

pub(crate) unsafe extern "system" fn create(
    physical: vk::PhysicalDevice,
    information: *const vk::DeviceCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::Device,
) -> vk::Result {
    let make = loaded!(current(), c"vkCreateDevice": vk::PFN_vkCreateDevice);
    let find = loaded!(current(), c"vkGetDeviceProcAddr": vk::PFN_vkGetDeviceProcAddr);
    let (Some(make), Some(find)) = (make, find) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let given = unsafe { &*information };
    let asked = unsafe {
        names(
            given.pp_enabled_extension_names,
            given.enabled_extension_count,
        )
    };
    let mut enabled: Vec<&CStr> = asked
        .iter()
        .map(|name| unsafe { CStr::from_ptr(*name) })
        .filter(|name| ![NATIVE_BUFFER, HARDWARE_BUFFER].contains(name) && !is_hidden(name))
        .collect();
    let known = device_extensions(physical);
    let missing = missing(physical);
    let pushes = (missing != Missing::default()).then_some(ash::khr::push_descriptor::NAME);
    for name in NEEDED.into_iter().chain(pushes) {
        let is_known = known.iter().any(|known| {
            known
                .extension_name_as_c_str()
                .is_ok_and(|known| known == name)
        });
        if is_known && !enabled.contains(&name) {
            enabled.push(name);
        }
    }
    let enabled: Vec<_> = enabled.iter().map(|name| name.as_ptr()).collect();
    let without_textures = unsafe { WithoutTextures::of(missing, given) };
    let information = vk::DeviceCreateInfo {
        p_enabled_features: without_textures.plain(),
        enabled_extension_count: enabled.len() as u32,
        pp_enabled_extension_names: enabled.as_ptr(),
        ..*given
    };
    let result = unsafe { make(physical, &information, std::ptr::null(), out) };
    drop(without_textures);
    if result != vk::Result::SUCCESS {
        return result;
    }
    let handle = unsafe { *out };
    let mut load = |name: &CStr| unsafe {
        find(handle, name.as_ptr()).map_or(std::ptr::null(), |found| found as *const c_void)
    };
    let instance = ash::InstanceFnV1_0::load(|name| match name == c"vkGetDeviceProcAddr" {
        true => find_by_any_name as *const c_void,
        false => std::ptr::null(),
    });
    let push = ash::khr::push_descriptor::DeviceFn::load(&mut load);
    let fns = unsafe { ash::Device::load(&instance, handle) };
    let device = Device {
        textures: Textures::new(physical, missing, &fns, push),
        handle,
        memory_fd: ash::khr::external_memory_fd::DeviceFn::load(&mut load),
        semaphore_fd: ash::khr::external_semaphore_fd::DeviceFn::load(&mut load),
        fence_fd: ash::khr::external_fence_fd::DeviceFn::load(&mut load),
        fns,
        signals: Signals::default(),
    };
    let mut devices = DEVICES.write();
    devices
        .get_or_insert_with(HashMap::new)
        .insert(handle.as_raw(), Arc::new(device));
    result
}

pub(crate) unsafe extern "system" fn destroy(handle: vk::Device, _: *const c_void) {
    let gone = DEVICES
        .write()
        .as_mut()
        .and_then(|devices| devices.remove(&handle.as_raw()));
    let Some(gone) = gone else {
        return;
    };
    if let Some(queues) = QUEUES.write().as_mut() {
        queues.retain(|_, (device, _)| *device != handle.as_raw());
    }
    if let Some(textures) = &gone.textures {
        unsafe { textures.destroy(&gone.fns) };
    }
    unsafe {
        gone.signals.destroy(&gone.fns);
        gone.fns.destroy_device(None);
    }
}

unsafe extern "system" fn find_by_any_name(
    handle: vk::Device,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    let find = loaded!(current(), c"vkGetDeviceProcAddr": vk::PFN_vkGetDeviceProcAddr)?;
    let found = unsafe { find(handle, name) };
    found.or_else(|| {
        let name = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
        let older = CString::new(format!("{name}KHR")).ok()?;
        unsafe { find(handle, older.as_ptr()) }
    })
}

fn remember(queue: *const vk::Queue, device: vk::Device, family: u32) {
    let queue = unsafe { queue.read() };
    let mut queues = QUEUES.write();
    queues
        .get_or_insert_with(HashMap::new)
        .insert(queue.as_raw(), (device.as_raw(), family));
}

pub(crate) unsafe extern "system" fn queue(
    handle: vk::Device,
    family: u32,
    index: u32,
    out: *mut vk::Queue,
) {
    if let Some(device) = device(handle) {
        unsafe { (device.fns.fp_v1_0().get_device_queue)(handle, family, index, out) };
        remember(out, handle, family);
    }
}

pub(crate) unsafe extern "system" fn queue2(
    handle: vk::Device,
    information: *const vk::DeviceQueueInfo2<'_>,
    out: *mut vk::Queue,
) {
    if let Some(device) = device(handle) {
        unsafe { (device.fns.fp_v1_1().get_device_queue2)(handle, information, out) };
        remember(out, handle, unsafe { (*information).queue_family_index });
    }
}

pub(crate) unsafe extern "system" fn find_command(handle: vk::Device, name: *const c_char) -> u64 {
    let name = unsafe { CStr::from_ptr(name) };
    let ask = loaded!(current(), c"vkGetDeviceProcAddr": vk::PFN_vkGetDeviceProcAddr);
    let look_up = || {
        let found = unsafe { ask?(handle, name.as_ptr()) };
        found.map(|command| command as *const ())
    };
    find(handle.as_raw() as usize, name, look_up).unwrap_or_default()
}
