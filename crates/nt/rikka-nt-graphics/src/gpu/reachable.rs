use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use rikka_nt_kernel::subsystem::{Width, release, reserve};
use rikka_sync::Mutex;
use rikka_vulkan::vk;

use super::Gpu;

pub(super) const EXTENSION: vk::Extension = vk::Extension::ExtMapMemoryPlaced;

pub(super) fn is_needed(gpu: &Gpu) -> bool {
    Width::of_process() == Width::Narrow && gpu.has_extension(EXTENSION)
}

pub(super) fn features() -> vk::PhysicalDeviceMapMemoryPlacedFeaturesEXT<'static> {
    vk::PhysicalDeviceMapMemoryPlacedFeaturesEXT::default()
        .memory_map_placed(true)
        .memory_unmap_reserve(true)
}

struct Driver {
    allocate: vk::PFN_vkAllocateMemory,
    free: vk::PFN_vkFreeMemory,
    map: vk::PFN_vkMapMemory2,
    unmap: vk::PFN_vkUnmapMemory2,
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
    let is_mapped = matches!(MEMORY.lock().get(&memory.as_raw()), Some((_, Some(_))));
    if is_mapped {
        let information = vk::MemoryUnmapInfo::default().memory(memory);
        let done = unsafe { unmap(device, &raw const information) };
        if done != vk::Result::SUCCESS {
            tracing::warn!("failed to unmap graphics memory: {done}");
        }
    }
    MEMORY.lock().remove(&memory.as_raw());
    if let Some(driver) = DRIVER.get() {
        unsafe { (driver.free)(device, memory, callbacks) };
    }
}

unsafe extern "system" fn map(
    device: vk::Device,
    asked: *const vk::MemoryMapInfo<'_>,
    to: *mut *mut c_void,
) -> vk::Result {
    let memory = unsafe { (*asked).memory };
    let mut known = MEMORY.lock();
    let (Some(driver), Some((len, place))) = (DRIVER.get(), known.get_mut(&memory.as_raw())) else {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    };
    let Ok(range) = reserve(*len as usize) else {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    };
    let address = range.start as *mut c_void;
    let mut wanted = vk::MemoryMapPlacedInfoEXT::default().placed_address(address);
    let information = vk::MemoryMapInfo::default()
        .flags(vk::MemoryMapFlags::PLACED_EXT)
        .memory(memory)
        .size(vk::WHOLE_SIZE)
        .push_next(&mut wanted);
    let done = unsafe { (driver.map)(device, &raw const information, to) };
    if done == vk::Result::SUCCESS {
        *place = Some(range.start);
    } else if let Err(status) = release(range.start) {
        tracing::warn!(%status, "failed to release addresses");
    }
    done
}

unsafe extern "system" fn unmap(
    device: vk::Device,
    asked: *const vk::MemoryUnmapInfo<'_>,
) -> vk::Result {
    let memory = unsafe { (*asked).memory };
    let mut known = MEMORY.lock();
    let (Some(driver), Some((_, place))) = (DRIVER.get(), known.get_mut(&memory.as_raw())) else {
        return vk::Result::ERROR_MEMORY_MAP_FAILED;
    };
    let information = vk::MemoryUnmapInfo::default()
        .flags(vk::MemoryUnmapFlags::RESERVE_EXT)
        .memory(memory);
    let done = unsafe { (driver.unmap)(device, &raw const information) };
    if done != vk::Result::SUCCESS {
        tracing::warn!("failed to unmap graphics memory: {done}");
    }
    if let Some(base) = place.take()
        && let Err(status) = release(base)
    {
        tracing::warn!(%status, "failed to release graphics memory");
    }
    done
}

pub(super) fn device(raw: &rikka_vulkan::Device) -> rikka_vulkan::Device {
    let mut commands = *raw.commands();
    DRIVER.get_or_init(|| Driver {
        allocate: commands.allocate_memory,
        free: commands.free_memory,
        map: commands.map_memory2,
        unmap: commands.unmap_memory2,
    });
    commands.allocate_memory = allocate;
    commands.free_memory = free;
    commands.map_memory2 = map;
    commands.unmap_memory2 = unmap;
    raw.with_commands(commands)
}
