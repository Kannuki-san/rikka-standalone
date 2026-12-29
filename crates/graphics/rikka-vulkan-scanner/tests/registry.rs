use rikka_vulkan_scanner::{Length, Registry, Type};

#[test]
fn promoted_names_lead_to_the_current_ones() {
    let registry = Registry::khronos().expect("the carried registry reads");
    for (old, current) in [
        ("VkSemaphoreTypeKHR", "VkSemaphoreType"),
        ("vkCmdPipelineBarrier2KHR", "vkCmdPipelineBarrier2"),
        ("VkMemoryMapInfoKHR", "VkMemoryMapInfo"),
        ("VkBuffer", "VkBuffer"),
    ] {
        assert_eq!(registry.current(old), current);
    }
}

#[test]
fn names_of_pointers_are_told_from_names_of_numbers() {
    let registry = Registry::khronos().expect("the carried registry reads");
    for name in ["VkRemoteAddressNV", "VkInternalHandleNV"] {
        assert!(matches!(registry.get(name), Some(Type::Address)), "{name}");
    }
    let size = registry.get("VkDeviceSize");
    assert!(matches!(size, Some(Type::Base(Some(to))) if to == "uint64_t"));
}

#[test]
fn members_keep_their_shape() {
    let registry = Registry::khronos().expect("the carried registry reads");
    let Some(Type::Record(instance)) = registry.get("VkAccelerationStructureInstanceKHR") else {
        panic!("instances are records");
    };
    let bits: Vec<_> = instance
        .members
        .iter()
        .map(|member| member.declaration.bits)
        .collect();
    assert_eq!(bits, [None, Some(24), Some(8), Some(24), Some(8), None]);

    let Some(Type::Record(memory)) = registry.get("VkPhysicalDeviceMemoryProperties") else {
        panic!("memory properties are records");
    };
    let heaps = memory
        .members
        .iter()
        .find(|member| member.name == "memoryHeaps")
        .expect("there are heaps");
    assert_eq!(
        heaps.declaration.arrays,
        [Length::Constant("VK_MAX_MEMORY_HEAPS".to_owned())]
    );
}
