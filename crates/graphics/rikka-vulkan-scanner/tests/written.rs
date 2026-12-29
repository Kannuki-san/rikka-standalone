use crate::written;

const EXTENSIONS: [&str; 5] = [
    "VK_EXT_debug_utils",
    "VK_EXT_descriptor_heap",
    "VK_KHR_acceleration_structure",
    "VK_KHR_device_address_commands",
    "VK_KHR_ray_query",
];

#[test]
fn names_follow_rust_and_drop_what_repeats() {
    let bindings = written(&EXTENSIONS, &["vkCmdCopyBuffer2"]);
    for expected in [
        "ExtDescriptorHeap = c\"VK_EXT_descriptor_heap\",",
        "BufferUsageFlags2: u64",
        "TYPE_2D = 1",
        "R8G8B8A8_UNORM = 37",
    ] {
        assert!(bindings.types.contains(expected), "no {expected} in types");
    }
    for expected in [
        "fn cmd_copy_memory(",
        "fn cmd_begin_debug_utils_label(",
        "fn get_physical_device_properties2(",
        "fn cmd_set_viewport(",
    ] {
        assert!(bindings.commands.contains(expected), "no {expected}");
    }
}

#[test]
fn replaced_commands_of_instances_have_only_their_type() {
    let bindings = written(&[], &["vkGetPhysicalDeviceProperties"]);
    assert!(
        bindings
            .types
            .contains("pub type PFN_vkGetPhysicalDeviceProperties =")
    );
    assert!(
        !bindings
            .commands
            .contains("fn get_physical_device_properties(")
    );
}

#[test]
fn bindings_are_the_same_every_time() {
    let first = written(&EXTENSIONS, &[]);
    let second = written(&EXTENSIONS, &[]);
    assert_eq!(first.types, second.types);
    assert_eq!(first.commands, second.commands);
}
