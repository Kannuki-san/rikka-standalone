use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_vulkan_registry::EXTENSIONS;
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::host::loader;

const OWN: [(&CStr, u32); 2] = [
    (vk::Extension::KhrWin32Surface.name(), 6),
    (vk::Extension::KhrGetSurfaceCapabilities2.name(), 1),
];

const HIDDEN: [&CStr; 9] = [
    c"VK_KHR_display",
    c"VK_KHR_get_display_properties2",
    c"VK_EXT_acquire_drm_display",
    c"VK_EXT_direct_mode_display",
    c"VK_EXT_display_surface_counter",
    c"VK_EXT_headless_surface",
    vk::Extension::KhrGetSurfaceCapabilities2.name(),
    vk::Extension::ExtLayerSettings.name(),
    c"VK_LUNARG_direct_driver_loading",
];

const NEEDED: [&CStr; 5] = [
    vk::Extension::KhrSurface.name(),
    c"VK_KHR_get_physical_device_properties2",
    c"VK_KHR_external_memory_capabilities",
    c"VK_KHR_external_semaphore_capabilities",
    c"VK_KHR_external_fence_capabilities",
];

static INSTANCES: Mutex<Vec<(vk::Instance, Vec<CString>)>> = Mutex::new(Vec::new());

pub(crate) fn latest() -> vk::Instance {
    let instances = INSTANCES.lock();
    instances
        .last()
        .map(|(instance, _)| *instance)
        .unwrap_or_default()
}

pub(crate) fn has(instance: vk::Instance, extension: &CStr) -> bool {
    let instances = INSTANCES.lock();
    let known = instances.iter().find(|(known, _)| *known == instance);
    known
        .is_some_and(|(_, extensions)| extensions.iter().any(|known| known.as_c_str() == extension))
}

pub(crate) fn current() -> Option<rikka_vulkan::Instance> {
    let handle = latest();
    let loader = loader()?;
    (!handle.is_null()).then(|| unsafe { rikka_vulkan::Instance::from_raw(handle, loader.find()) })
}

pub(crate) fn result(result: Result<(), vk::Result>) -> vk::Result {
    result.err().unwrap_or(vk::Result::SUCCESS)
}

pub(crate) unsafe fn give<T: Copy>(all: &[T], count: *mut u32, to: *mut T) -> vk::Result {
    let count = unsafe { &mut *count };
    if to.is_null() {
        *count = all.len() as u32;
        return vk::Result::SUCCESS;
    }
    let given = all.len().min(*count as usize);
    unsafe { std::ptr::copy_nonoverlapping(all.as_ptr(), to, given) };
    *count = given as u32;
    if given < all.len() {
        vk::Result::INCOMPLETE
    } else {
        vk::Result::SUCCESS
    }
}

pub(crate) unsafe fn names<'a>(count: u32, names: *const *const c_char) -> Vec<&'a CStr> {
    (0..count as usize)
        .map(|index| unsafe { CStr::from_ptr(names.add(index).read()) })
        .collect()
}

pub(crate) fn property(name: &CStr, version: u32) -> vk::ExtensionProperties {
    let mut property = vk::ExtensionProperties {
        spec_version: version,
        ..vk::ExtensionProperties::default()
    };
    let bytes = name.to_bytes_with_nul();
    for (to, from) in property.extension_name.iter_mut().zip(bytes) {
        *to = *from as c_char;
    }
    property
}

pub(crate) fn is_known(property: &vk::ExtensionProperties) -> bool {
    let name = property.extension_name();
    EXTENSIONS
        .iter()
        .any(|known| known.as_bytes() == name.to_bytes())
}

fn of_host() -> Vec<vk::ExtensionProperties> {
    let Some(loader) = loader() else {
        return Vec::new();
    };
    unsafe { loader.enumerate_instance_extension_properties(None) }.unwrap_or_default()
}

fn offered() -> Vec<vk::ExtensionProperties> {
    let mut all = of_host();
    all.retain(|property| is_known(property) && !HIDDEN.contains(&property.extension_name()));
    all.extend(OWN.map(|(name, version)| property(name, version)));
    all
}

pub(crate) fn lacks(offered: &[vk::ExtensionProperties], name: &CStr) -> bool {
    !offered
        .iter()
        .any(|property| property.extension_name() == name)
}

pub(crate) unsafe extern "C" fn extensions(
    layer: *const c_char,
    count: *mut u32,
    to: *mut vk::ExtensionProperties,
) -> vk::Result {
    if !layer.is_null() {
        return vk::Result::ERROR_LAYER_NOT_PRESENT;
    }
    unsafe { give(&offered(), count, to) }
}

pub(crate) unsafe extern "C" fn layers(
    count: *mut u32,
    to: *mut vk::LayerProperties,
) -> vk::Result {
    unsafe { give(&[], count, to) }
}

pub(crate) unsafe extern "C" fn create(
    information: *const vk::InstanceCreateInfo<'_>,
    _allocator: *const c_void,
    instance: *mut vk::Instance,
) -> vk::Result {
    let Some(loader) = loader() else {
        return vk::Result::ERROR_INCOMPATIBLE_DRIVER;
    };
    let mut information = unsafe { *information };
    if information.enabled_layer_count != 0 {
        return vk::Result::ERROR_LAYER_NOT_PRESENT;
    }
    let asked = unsafe {
        names(
            information.enabled_extension_count,
            information.pp_enabled_extension_names,
        )
    };
    let offered = offered();
    if let Some(missing) = asked.iter().find(|name| lacks(&offered, name)) {
        tracing::warn!(?missing, "program asks for an extension there is not");
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    }
    let host = of_host();
    let mut wanted: Vec<_> = asked
        .iter()
        .copied()
        .filter(|name| !OWN.iter().any(|(own, _)| own == name))
        .collect();
    for name in NEEDED {
        if !wanted.contains(&name) && !lacks(&host, name) {
            wanted.push(name);
        }
    }
    let pointers: Vec<_> = wanted.iter().map(|name| name.as_ptr()).collect();
    information.enabled_extension_count = pointers.len() as u32;
    information.pp_enabled_extension_names = pointers.as_ptr();
    information.p_next = std::ptr::null();
    match unsafe { loader.create_instance(&information) } {
        Ok(made) => {
            let made = made.handle();
            let asked = asked.into_iter().map(CStr::to_owned).collect();
            INSTANCES.lock().push((made, asked));
            unsafe { *instance = made };
            vk::Result::SUCCESS
        }
        Err(error) => {
            tracing::warn!("failed to make instance of Vulkan: {error}");
            error
        }
    }
}

pub(crate) unsafe extern "C" fn destroy(instance: vk::Instance, _allocator: *const c_void) {
    let Some(loader) = loader() else {
        return;
    };
    if instance.is_null() {
        return;
    }
    INSTANCES.lock().retain(|(known, _)| *known != instance);
    unsafe { rikka_vulkan::Instance::from_raw(instance, loader.find()).destroy_instance() };
}

pub(crate) unsafe extern "C" fn create_messenger(
    _instance: vk::Instance,
    _information: *const c_void,
    _allocator: *const c_void,
    messenger: *mut u64,
) -> vk::Result {
    static LAST: AtomicU64 = AtomicU64::new(0);
    unsafe { *messenger = LAST.fetch_add(1, Ordering::Relaxed) + 1 };
    vk::Result::SUCCESS
}

pub(crate) unsafe extern "C" fn destroy_messenger(
    _instance: vk::Instance,
    _messenger: u64,
    _allocator: *const c_void,
) {
}
