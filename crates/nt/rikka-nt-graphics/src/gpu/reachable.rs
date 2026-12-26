use std::collections::BTreeMap;
use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use ash::{ext, khr, vk};
use rikka_nt_kernel::subsystem::{Width, release, reserve};
use rikka_sync::Mutex;
use vk::Handle as _;

use super::Gpu;

pub(super) const EXTENSIONS: [&CStr; 2] = [khr::map_memory2::NAME, ext::map_memory_placed::NAME];

pub(super) fn is_needed(gpu: &Gpu) -> bool {
    Width::of_process() == Width::Narrow
        && EXTENSIONS.into_iter().all(|name| gpu.has_extension(name))
}

pub(super) fn features() -> vk::PhysicalDeviceMapMemoryPlacedFeaturesEXT<'static> {
    vk::PhysicalDeviceMapMemoryPlacedFeaturesEXT::default()
        .memory_map_placed(true)
        .memory_unmap_reserve(true)
}

struct Driver {
    allocate: vk::PFN_vkAllocateMemory,
    free: vk::PFN_vkFreeMemory,
    maps: khr::map_memory2::Device,
}

static DRIVER: OnceLock<Driver> = OnceLock::new();

static MEMORY: Mutex<BTreeMap<u64, (u64, Option<usize>)>> = Mutex::new(BTreeMap::new());

unsafe extern "system" fn allocate(
    device: vk::Device,
    information: *const vk::MemoryAllocateInfo<'_>,
    callbacks: *const vk::AllocationCallbacks<'_>,
    memory: *mut vk::DeviceMemory,
) -> vk::Result {
    let Some(driver) = DRIVER.get() else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let done = unsafe { (driver.allocate)(device, information, callbacks, memory) };
    if done == vk::Result::SUCCESS {
        let (memory, len) = unsafe { ((*memory).as_raw(), (*information).allocation_size) };
        MEMORY.lock().insert(memory, (len, None));
    }
    done
}

unsafe extern "system" fn free(
    device: vk::Device,
    memory: vk::DeviceMemory,
    callbacks: *const vk::AllocationCallbacks<'_>,
) {
    MEMORY.lock().remove(&memory.as_raw());
    if let Some(driver) = DRIVER.get() {
        unsafe { (driver.free)(device, memory, callbacks) };
    }
}

unsafe extern "system" fn map(
    _device: vk::Device,
    memory: vk::DeviceMemory,
    _offset: vk::DeviceSize,
    _len: vk::DeviceSize,
    _flags: vk::MemoryMapFlags,
    to: *mut *mut c_void,
) -> vk::Result {
    let mut known = MEMORY.lock();
    let (Some(driver), Some((len, place))) = (DRIVER.get(), known.get_mut(&memory.as_raw())) else {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    };
    let Ok(range) = reserve(*len as usize) else {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    };
    let address = range.start as *mut c_void;
    let mut wanted = vk::MemoryMapPlacedInfoEXT::default().placed_address(address);
    let information = vk::MemoryMapInfoKHR::default()
        .flags(vk::MemoryMapFlags::PLACED_EXT)
        .memory(memory)
        .size(vk::WHOLE_SIZE)
        .push_next(&mut wanted);
    let maps = &driver.maps;
    let done = unsafe { (maps.fp().map_memory2_khr)(maps.device(), &raw const information, to) };
    if done == vk::Result::SUCCESS {
        *place = Some(range.start);
    } else if let Err(status) = release(range.start) {
        tracing::warn!(%status, "failed to release addresses");
    }
    done
}

unsafe extern "system" fn unmap(_device: vk::Device, memory: vk::DeviceMemory) {
    let mut known = MEMORY.lock();
    let (Some(driver), Some((_, place))) = (DRIVER.get(), known.get_mut(&memory.as_raw())) else {
        return;
    };
    let information = vk::MemoryUnmapInfoKHR::default()
        .flags(vk::MemoryUnmapFlagsKHR::RESERVE_EXT)
        .memory(memory);
    let maps = &driver.maps;
    let done = unsafe { (maps.fp().unmap_memory2_khr)(maps.device(), &raw const information) };
    if done != vk::Result::SUCCESS {
        tracing::warn!("failed to unmap graphics memory: {done}");
    }
    if let Some(base) = place.take()
        && let Err(status) = release(base)
    {
        tracing::warn!(%status, "failed to release graphics memory");
    }
}

pub(super) fn device(instance: &ash::Instance, raw: &ash::Device) -> ash::Device {
    let mut first = raw.fp_v1_0().clone();
    DRIVER.get_or_init(|| Driver {
        allocate: first.allocate_memory,
        free: first.free_memory,
        maps: khr::map_memory2::Device::new(instance, raw),
    });
    first.allocate_memory = allocate;
    first.free_memory = free;
    first.map_memory = map;
    first.unmap_memory = unmap;
    ash::Device::from_parts_1_3(
        raw.handle(),
        first,
        raw.fp_v1_1().clone(),
        raw.fp_v1_2().clone(),
        raw.fp_v1_3().clone(),
    )
}
