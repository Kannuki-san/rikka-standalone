use std::sync::OnceLock;

use rikka_vulkan::vk;

use super::Gpu;

const RESERVE: u64 = 384 << 20;

struct Limited {
    gpu: &'static Gpu,
    allocate: vk::PFN_vkAllocateMemory,
}

static LIMITED: [OnceLock<Limited>; 2] = [const { OnceLock::new() }; 2];

pub(super) const PLAIN: usize = 0;
pub(super) const REACHABLE: usize = 1;

impl Gpu {
    fn is_near(&self, kind: u32) -> bool {
        self.memory.memory_types()[kind as usize]
            .property_flags
            .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
    }

    pub(super) fn far_kinds(&self) -> u32 {
        (0..self.memory.memory_type_count)
            .filter(|kind| !self.is_near(*kind))
            .fold(0, |kinds, kind| kinds | 1 << kind)
    }

    fn has_room_for(&self, len: u64) -> bool {
        const IS_OWN: bool = true;
        let (budget, used) = self.memory_use(IS_OWN);
        used.saturating_add(len).saturating_add(RESERVE) <= budget
    }
}

unsafe extern "system" fn allocate<const WHICH: usize>(
    device: vk::Device,
    information: *const vk::MemoryAllocateInfo<'_>,
    callbacks: *const vk::AllocationCallbacks<'_>,
    memory: *mut vk::DeviceMemory,
) -> vk::Result {
    let Some(Limited { gpu, allocate }) = LIMITED[WHICH].get() else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let (kind, len) = unsafe {
        (
            (*information).memory_type_index,
            (*information).allocation_size,
        )
    };
    if gpu.is_near(kind) && !gpu.has_room_for(len) {
        return vk::Result::ERROR_OUT_OF_DEVICE_MEMORY;
    }
    unsafe { allocate(device, information, callbacks, memory) }
}

pub(super) fn limited<const WHICH: usize>(
    gpu: &'static Gpu,
    raw: &rikka_vulkan::Device,
) -> rikka_vulkan::Device {
    if gpu.far_kinds() == 0 {
        return raw.clone();
    }
    let mut commands = *raw.commands();
    LIMITED[WHICH].get_or_init(|| Limited {
        gpu,
        allocate: commands.allocate_memory,
    });
    commands.allocate_memory = allocate::<WHICH>;
    raw.with_commands(commands)
}
