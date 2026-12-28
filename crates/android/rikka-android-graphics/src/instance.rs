use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use ash::vk::{self, Handle as _};
use rikka_android_cpu::{HostFunction, guest_pointer};
use rikka_sync::RwLock;

use crate::commands::{find, global, loaded};
use crate::driver::Driver;

const DEVICE_TAG: u32 = 0x4857_4454;
const DEVICE_VERSION: u32 = 1;
const NO_DEVICE: i32 = -libc::ENODEV;

/// What the driver of Android's own loader looks like.
#[repr(C)]
struct HardwareDevice {
    tag: u32,
    version: u32,
    module: usize,
    reserved: [u64; 12],
    close: u64,
    enumerate_extensions: u64,
    create_instance: u64,
    find_command: u64,
}

/// The instance commands are looked up with. Programs have one, and those with
/// more use the same driver for all.
static INSTANCE: RwLock<u64> = RwLock::new(0);

pub(crate) fn current() -> vk::Instance {
    vk::Instance::from_raw(*INSTANCE.read())
}

/// Opens the driver, as Android opens those of makers.
pub(crate) extern "C" fn open(
    module: usize,
    _name: *const c_char,
    device: *mut *const c_void,
) -> i32 {
    static DEVICE: OnceLock<Option<HardwareDevice>> = OnceLock::new();
    let made = DEVICE.get_or_init(|| {
        Driver::get()?;
        let pointer = |name| find(0, name, || None);
        Some(HardwareDevice {
            tag: DEVICE_TAG,
            version: DEVICE_VERSION,
            module,
            reserved: [0; 12],
            close: guest_pointer(HostFunction::new(close as *const (), 0))?,
            enumerate_extensions: pointer(c"vkEnumerateInstanceExtensionProperties")?,
            create_instance: pointer(c"vkCreateInstance")?,
            find_command: pointer(c"vkGetInstanceProcAddr")?,
        })
    });
    match made {
        Some(made) => {
            unsafe { device.write((&raw const *made).cast()) };
            0
        }
        None => NO_DEVICE,
    }
}

extern "C" fn close(_: *const c_void) -> i32 {
    0
}

/// Whether an extension is about windows of the host or calls back into the
/// program, neither of which programs of Android can use.
fn is_hidden(name: &CStr) -> bool {
    const PARTS: [&str; 7] = [
        "surface",
        "display",
        "swapchain",
        "headless",
        "debug_utils",
        "debug_report",
        "direct_mode",
    ];
    let name = name.to_string_lossy();
    PARTS.iter().any(|part| name.contains(part))
}

/// Answers a question for a list, whose room the caller may not know yet.
pub(crate) unsafe fn list<T: Copy>(items: &[T], count: *mut u32, out: *mut T) -> vk::Result {
    unsafe {
        if out.is_null() {
            count.write(items.len() as u32);
            return vk::Result::SUCCESS;
        }
        let room = (count.read() as usize).min(items.len());
        out.copy_from_nonoverlapping(items.as_ptr(), room);
        count.write(room as u32);
        match room < items.len() {
            true => vk::Result::INCOMPLETE,
            false => vk::Result::SUCCESS,
        }
    }
}

pub(crate) unsafe extern "system" fn extensions(
    layer: *const c_char,
    count: *mut u32,
    out: *mut vk::ExtensionProperties,
) -> vk::Result {
    let Some(ask) = global(c"vkEnumerateInstanceExtensionProperties") else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let ask: vk::PFN_vkEnumerateInstanceExtensionProperties = unsafe { std::mem::transmute(ask) };
    let mut known = 0;
    unsafe {
        let _ = ask(layer, &mut known, std::ptr::null_mut());
        let mut all = vec![vk::ExtensionProperties::default(); known as usize];
        let _ = ask(layer, &mut known, all.as_mut_ptr());
        all.truncate(known as usize);
        all.retain(|extension| {
            extension
                .extension_name_as_c_str()
                .is_ok_and(|name| !is_hidden(name))
        });
        list(&all, count, out)
    }
}

pub(crate) unsafe extern "system" fn create(
    information: *const vk::InstanceCreateInfo<'_>,
    _: *const c_void,
    out: *mut vk::Instance,
) -> vk::Result {
    let Some(make) = global(c"vkCreateInstance") else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let make: vk::PFN_vkCreateInstance = unsafe { std::mem::transmute(make) };
    let given = unsafe { &*information };
    let names = unsafe {
        names(
            given.pp_enabled_extension_names,
            given.enabled_extension_count,
        )
    };
    let kept: Vec<_> = names
        .iter()
        .filter(|name| !is_hidden(unsafe { CStr::from_ptr(**name) }))
        .copied()
        .collect();
    let information = vk::InstanceCreateInfo {
        enabled_extension_count: kept.len() as u32,
        pp_enabled_extension_names: kept.as_ptr(),
        enabled_layer_count: 0,
        ..*given
    };
    let result = unsafe { make(&information, std::ptr::null(), out) };
    if result == vk::Result::SUCCESS {
        *INSTANCE.write() = unsafe { *out }.as_raw();
    }
    result
}

pub(crate) unsafe fn names<'a>(start: *const *const c_char, count: u32) -> &'a [*const c_char] {
    match count {
        0 => &[],
        count => unsafe { std::slice::from_raw_parts(start, count as usize) },
    }
}

pub(crate) unsafe extern "system" fn find_command(
    instance: vk::Instance,
    name: *const c_char,
) -> u64 {
    let name = unsafe { CStr::from_ptr(name) };
    let look_up = || Driver::get()?.command(instance, name);
    find(instance.as_raw() as usize, name, look_up).unwrap_or_default()
}

/// Asks the driver for what a device of the machine can do.
pub(crate) fn device_extensions(physical: vk::PhysicalDevice) -> Vec<vk::ExtensionProperties> {
    let ask = loaded!(
        current(),
        c"vkEnumerateDeviceExtensionProperties": vk::PFN_vkEnumerateDeviceExtensionProperties
    );
    let Some(ask) = ask else {
        return Vec::new();
    };
    let mut count = 0;
    unsafe {
        let _ = ask(physical, std::ptr::null(), &mut count, std::ptr::null_mut());
        let mut all = vec![vk::ExtensionProperties::default(); count as usize];
        let _ = ask(physical, std::ptr::null(), &mut count, all.as_mut_ptr());
        all.truncate(count as usize);
        all
    }
}

/// Whether fences can be handed on. Android's own swap chains let images be
/// made before their buffers exist if fences come from files, which no driver
/// of the host can do for buffers it has not seen.
pub(crate) unsafe extern "system" fn fence_properties(
    physical: vk::PhysicalDevice,
    question: *const vk::PhysicalDeviceExternalFenceInfo<'_>,
    out: *mut vk::ExternalFenceProperties<'_>,
) {
    let ask = loaded!(
        current(),
        c"vkGetPhysicalDeviceExternalFenceProperties":
            vk::PFN_vkGetPhysicalDeviceExternalFenceProperties
    );
    let Some(ask) = ask else {
        return;
    };
    unsafe {
        ask(physical, question, out);
        if (*question).handle_type == vk::ExternalFenceHandleTypeFlags::SYNC_FD {
            (*out).external_fence_features &= !vk::ExternalFenceFeatureFlags::IMPORTABLE;
        }
    }
}
