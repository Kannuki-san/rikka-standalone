use std::collections::HashMap;
use std::ffi::CStr;

use ash::vk;
use rikka_android_cpu::{HostFunction, guest_pointer};
use rikka_nt_vulkan_registry::command;
use rikka_sync::Mutex;

use crate::driver::Driver;
use crate::{device, images, instance, signals};

const REGISTERS: u8 = 6;
const FLOAT_REGISTERS: u32 = 8;

/// The commands programs have asked for, as they can call them.
static KNOWN: Mutex<Option<HashMap<(usize, String), u64>>> = Mutex::new(None);

/// Commands that need something else than what the driver does.
fn own(name: &str) -> Option<*const ()> {
    Some(match name {
        "vkGetInstanceProcAddr" => instance::find_command as *const (),
        "vkGetDeviceProcAddr" => device::find_command as *const (),
        "vkEnumerateInstanceExtensionProperties" => instance::extensions as *const (),
        "vkCreateInstance" => instance::create as *const (),
        "vkEnumerateDeviceExtensionProperties" => device::extensions as *const (),
        "vkCreateDevice" => device::create as *const (),
        "vkGetDeviceQueue" => device::queue as *const (),
        "vkGetDeviceQueue2" => device::queue2 as *const (),
        "vkGetPhysicalDeviceImageFormatProperties2"
        | "vkGetPhysicalDeviceImageFormatProperties2KHR" => images::format_properties as *const (),
        "vkGetPhysicalDeviceExternalFenceProperties"
        | "vkGetPhysicalDeviceExternalFencePropertiesKHR" => {
            instance::fence_properties as *const ()
        }
        "vkCreateImage" => images::create as *const (),
        "vkDestroyImage" => images::destroy as *const (),
        "vkAllocateMemory" => images::allocate as *const (),
        "vkGetAndroidHardwareBufferPropertiesANDROID" => images::buffer_properties as *const (),
        "vkGetMemoryAndroidHardwareBufferANDROID" => images::export as *const (),
        "vkGetSwapchainGrallocUsageANDROID" => images::usage as *const (),
        "vkGetSwapchainGrallocUsage2ANDROID" => images::usage2 as *const (),
        "vkGetSwapchainGrallocUsage3ANDROID" => images::usage3 as *const (),
        "vkGetSwapchainGrallocUsage4ANDROID" => images::usage3 as *const (),
        "vkAcquireImageANDROID" => signals::acquire as *const (),
        "vkQueueSignalReleaseImageANDROID" => signals::release as *const (),
        _ => return None,
    })
}

/// How a command takes its arguments. Callbacks for memory stay with the
/// caller, for the host cannot call them.
fn shape(name: &str, address: *const ()) -> HostFunction {
    let Some(command) = command(name) else {
        return HostFunction::new(address, 0);
    };
    let floats = command.floats.count_ones();
    let wholes = command.count() - floats as u8;
    let on_stack =
        wholes.saturating_sub(REGISTERS) + floats.saturating_sub(FLOAT_REGISTERS) as u8;
    let function = HostFunction::new(address, on_stack);
    match command.allocator() {
        Some(allocator) if allocator < REGISTERS.into() => function.ignoring(allocator),
        _ => function,
    }
}

/// A command as a program can call it, for an instance or one of its devices.
pub(crate) fn find(
    scope: usize,
    name: &CStr,
    look_up: impl FnOnce() -> Option<*const ()>,
) -> Option<u64> {
    let name = name.to_str().ok()?;
    let mut known = KNOWN.lock();
    let known = known.get_or_insert_with(HashMap::new);
    let own = own(name);
    let key = (if own.is_some() { 0 } else { scope }, name.to_owned());
    if let Some(pointer) = known.get(&key) {
        return Some(*pointer);
    }
    let address = own.or_else(look_up)?;
    let pointer = guest_pointer(shape(name, address))?;
    known.insert(key, pointer);
    Some(pointer)
}

/// Loads a command of the driver to call it from here.
macro_rules! loaded {
    ($instance:expr, $name:literal: $kind:ty) => {
        $crate::driver::Driver::get()
            .and_then(|driver| driver.command($instance, $name))
            .map(|address| unsafe { std::mem::transmute::<*const (), $kind>(address) })
    };
}

pub(crate) use loaded;

/// Finds a command that belongs to no instance.
pub(crate) fn global(name: &CStr) -> Option<*const ()> {
    Driver::get()?.command(vk::Instance::null(), name)
}
