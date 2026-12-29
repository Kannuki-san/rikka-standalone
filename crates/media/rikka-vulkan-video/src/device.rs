use std::any::Any;
use std::sync::Arc;

use rikka_gpu::{Gpu, VideoDeviceHandles};
use rikka_vulkan::{Device, Instance, vk};

use crate::error::{Error, Result};

pub(crate) struct VideoDevice {
    pub(crate) instance: Instance,
    pub(crate) device: Device,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) graphics_family: u32,
    pub(crate) encode_family: u32,
    pub(crate) encode_ops: vk::VideoCodecOperationFlagsKHR,
    pub(crate) full_chroma: bool,
    pub(crate) queue: vk::Queue,
    pub(crate) memory: vk::PhysicalDeviceMemoryProperties,
    pub(crate) name: String,
    _keepalive: Arc<dyn Any + Send + Sync>,
}

impl VideoDevice {
    pub(crate) fn open(gpu: &Gpu) -> Result<Arc<VideoDevice>> {
        let handles = gpu.video_device().ok_or(Error::NoVideoQueue)?;
        VideoDevice::from_handles(handles).map(Arc::new)
    }

    fn from_handles(handles: VideoDeviceHandles) -> Result<VideoDevice> {
        let family = handles
            .queue_families
            .iter()
            .find(|family| family.flags.contains(vk::QueueFlags::VIDEO_ENCODE_KHR))
            .copied()
            .ok_or(Error::NoVideoQueue)?;
        let (instance, device) = (handles.instance.clone(), handles.device.clone());
        let queue = unsafe { device.get_device_queue(family.index, 0) };
        let memory = unsafe { instance.device_memory(handles.physical_device) };
        let properties = unsafe { instance.device_properties(handles.physical_device) };
        let name = properties.device_name().to_string_lossy().into_owned();
        Ok(VideoDevice {
            instance,
            device,
            physical: handles.physical_device,
            graphics_family: handles.graphics_queue_family,
            encode_family: family.index,
            encode_ops: family.video_ops,
            full_chroma: handles.features.full_chroma,
            queue,
            memory,
            name,
            _keepalive: handles.keepalive(),
        })
    }

    pub(crate) fn families(&self) -> Vec<u32> {
        let mut families = vec![self.graphics_family];
        if self.encode_family != self.graphics_family {
            families.push(self.encode_family);
        }
        families
    }

    pub(crate) fn memory_type(
        &self,
        bits: u32,
        wanted: vk::MemoryPropertyFlags,
        fallback: vk::MemoryPropertyFlags,
    ) -> Result<u32> {
        self.memory
            .find_type(bits, wanted)
            .or_else(|| self.memory.find_type(bits, fallback))
            .ok_or(Error::NoMemoryType)
    }

    pub(crate) fn allocate(
        &self,
        requirements: vk::MemoryRequirements,
        wanted: vk::MemoryPropertyFlags,
        fallback: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory> {
        let index = self.memory_type(requirements.memory_type_bits, wanted, fallback)?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index);
        Ok(unsafe { self.device.allocate_memory(&info) }?)
    }
}

impl std::fmt::Debug for VideoDevice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoDevice")
            .field("name", &self.name)
            .field("encode_family", &self.encode_family)
            .finish_non_exhaustive()
    }
}
