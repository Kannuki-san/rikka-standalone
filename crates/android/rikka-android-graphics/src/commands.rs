use std::collections::HashMap;
use std::ffi::CStr;

use rikka_android_cpu::{HostFunction, guest_pointer};
use rikka_nt_vulkan_registry::command;
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use crate::driver::Driver;
use crate::{device, images, instance, signals, split, textures};

const REGISTERS: u8 = 6;
const FLOAT_REGISTERS: u32 = 8;

static KNOWN: Mutex<Option<HashMap<(usize, String), u64>>> = Mutex::new(None);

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
        "vkCreateImageView" => images::view as *const (),
        "vkCreateSamplerYcbcrConversion" | "vkCreateSamplerYcbcrConversionKHR" => {
            split::conversion as *const ()
        }
        "vkAllocateMemory" => images::allocate as *const (),
        "vkGetAndroidHardwareBufferPropertiesANDROID" => images::buffer_properties as *const (),
        "vkGetMemoryAndroidHardwareBufferANDROID" => images::export as *const (),
        "vkGetSwapchainGrallocUsageANDROID" => images::usage as *const (),
        "vkGetSwapchainGrallocUsage2ANDROID" => images::usage2 as *const (),
        "vkGetSwapchainGrallocUsage3ANDROID" => images::usage3 as *const (),
        "vkGetSwapchainGrallocUsage4ANDROID" => images::usage3 as *const (),
        "vkAcquireImageANDROID" => signals::acquire as *const (),
        "vkQueueSignalReleaseImageANDROID" => signals::release as *const (),
        "vkDestroyDevice" => device::destroy as *const (),
        _ => return textures::own(name),
    })
}

fn shape(name: &str, address: *const ()) -> HostFunction {
    let Some(command) = command(name) else {
        return HostFunction::new(address, 0);
    };
    let floats = command.floats.count_ones();
    let wholes = command.count() - floats as u8;
    let on_stack = wholes.saturating_sub(REGISTERS) + floats.saturating_sub(FLOAT_REGISTERS) as u8;
    let function = HostFunction::new(address, on_stack);
    match command.allocator() {
        Some(allocator) if allocator < REGISTERS.into() => function.ignoring(allocator),
        _ => function,
    }
}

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

macro_rules! loaded {
    ($instance:expr, $name:literal: $kind:ty) => {
        $crate::driver::Driver::get()
            .and_then(|driver| driver.command($instance, $name))
            .map(|address| unsafe { std::mem::transmute::<*const (), $kind>(address) })
    };
}

pub(crate) use loaded;

pub(crate) fn global(name: &CStr) -> Option<*const ()> {
    Driver::get()?.command(vk::Instance::null(), name)
}
