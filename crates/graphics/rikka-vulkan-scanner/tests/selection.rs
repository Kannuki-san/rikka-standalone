use rikka_vulkan_scanner::{Error, Registry, Selected};

use crate::{chosen, selected};

#[test]
fn what_newer_commands_replaced_stays_away_unless_asked_for() {
    let heap = ["VK_KHR_device_address_commands"];
    let current = selected(&heap, &[]);
    assert!(current.commands.contains("vkCmdCopyMemoryKHR"));
    assert!(!current.commands.contains("vkCmdCopyBuffer2"));
    assert!(!current.replaced.contains("vkCmdCopyBuffer2"));

    let asked = selected(&heap, &["vkCmdCopyBuffer2"]);
    assert!(!asked.commands.contains("vkCmdCopyBuffer2"));
    assert!(asked.replaced.contains("vkCmdCopyBuffer2"));
    assert!(asked.types.contains("VkCopyBufferInfo2"));
}

#[test]
fn an_extension_brings_what_it_reaches_and_no_more() {
    let plain = selected(&[], &[]);
    let rays = selected(&["VK_KHR_acceleration_structure"], &[]);
    for name in [
        "VkAccelerationStructureKHR",
        "VkAccelerationStructureInstanceKHR",
        "VkGeometryInstanceFlagsKHR",
    ] {
        assert!(!plain.types.contains(name), "{name} came unasked");
        assert!(rays.types.contains(name), "{name} is missing");
    }
}

#[test]
fn what_no_registry_has_is_an_error() {
    let registry = Registry::khronos().expect("the carried registry reads");
    let unknown = Selected::of(&registry, &chosen(&["VK_EXT_wishful_thinking"], &[]));
    assert!(matches!(unknown, Err(Error::Unknown(name)) if name == "VK_EXT_wishful_thinking"));

    let never_replaced = Selected::of(&registry, &chosen(&[], &["vkCmdDispatch"]));
    assert!(
        matches!(never_replaced, Err(Error::Command { command, .. }) if command == "vkCmdDispatch")
    );
}

#[test]
fn an_extension_keeps_what_it_calls_legacy_itself_when_nothing_follows() {
    let streams = selected(&["VK_EXT_transform_feedback"], &[]);
    assert!(streams.commands.contains("vkCmdBeginTransformFeedbackEXT"));

    let rays = selected(&["VK_KHR_acceleration_structure"], &[]);
    assert!(!rays.commands.contains("vkBuildAccelerationStructuresKHR"));
    assert!(
        rays.commands
            .contains("vkCmdBuildAccelerationStructuresKHR")
    );
}
