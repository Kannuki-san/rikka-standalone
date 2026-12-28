mod images;
mod physical;
mod recording;

use std::collections::HashMap;
use std::sync::Arc;

use ash::{khr, vk};
use rikka_android_textures::{Compressed, Decoder};
use rikka_sync::{Mutex, RwLock};

pub(crate) use self::physical::{Missing, WithoutTextures, made_with, missing};

pub(crate) struct Textures {
    decoder: Decoder,
    push: khr::push_descriptor::DeviceFn,
    missing: Missing,
    images: RwLock<HashMap<u64, Arc<Image>>>,
}

struct Image {
    format: Compressed,
    usage: vk::ImageUsageFlags,
    views: Mutex<HashMap<u32, vk::ImageView>>,
}

pub(crate) fn own(name: &str) -> Option<*const ()> {
    let command = match name {
        "vkGetPhysicalDeviceFeatures" => physical::features as *const (),
        "vkGetPhysicalDeviceFeatures2" | "vkGetPhysicalDeviceFeatures2KHR" => {
            physical::features2 as *const ()
        }
        "vkGetPhysicalDeviceFormatProperties" => physical::format as *const (),
        "vkGetPhysicalDeviceFormatProperties2" | "vkGetPhysicalDeviceFormatProperties2KHR" => {
            physical::format2 as *const ()
        }
        "vkGetPhysicalDeviceImageFormatProperties" => physical::image_format as *const (),
        "vkGetPhysicalDeviceQueueFamilyProperties" => physical::queues as *const (),
        "vkGetPhysicalDeviceQueueFamilyProperties2"
        | "vkGetPhysicalDeviceQueueFamilyProperties2KHR" => physical::queues2 as *const (),
        "vkCreateImageView" => images::view as *const (),
        "vkGetDeviceImageMemoryRequirements" | "vkGetDeviceImageMemoryRequirementsKHR" => {
            images::image_needs as *const ()
        }
        "vkCreateBuffer" => images::buffer as *const (),
        "vkGetDeviceBufferMemoryRequirements" | "vkGetDeviceBufferMemoryRequirementsKHR" => {
            images::buffer_needs as *const ()
        }
        "vkAllocateCommandBuffers" => recording::allocate as *const (),
        "vkFreeCommandBuffers" => recording::free as *const (),
        "vkDestroyCommandPool" => recording::destroy_pool as *const (),
        "vkBeginCommandBuffer" => recording::begin as *const (),
        "vkCmdBindPipeline" => recording::bind_pipeline as *const (),
        "vkCmdBindDescriptorSets" => recording::bind_sets as *const (),
        "vkCmdCopyBufferToImage" => recording::copy as *const (),
        "vkCmdCopyBufferToImage2" | "vkCmdCopyBufferToImage2KHR" => recording::copy2 as *const (),
        _ => return None,
    };
    physical::is_any_missing().then_some(command)
}
