use std::ffi::c_void;

use rikka_vulkan::vk;
use vk::TaggedStructure as _;

#[test]
fn chains_keep_everything_pushed() {
    let mut older = vk::PhysicalDeviceVulkan13Features::default();
    let mut newer = vk::PhysicalDeviceVulkan14Features::default();
    let mut last = vk::PhysicalDeviceVulkan12Features::default();
    let mut joined = vk::PhysicalDeviceVulkan11Features {
        p_next: (&raw mut last).cast::<c_void>(),
        ..Default::default()
    };
    let features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut older)
        .push_next(&mut newer)
        .push_next(&mut joined);

    let mut found = Vec::new();
    let mut next = features.p_next.cast::<vk::BaseOutStructure<'_>>();
    while let Some(structure) = unsafe { next.as_ref() } {
        found.push(structure.s_type);
        next = structure.p_next;
    }
    assert_eq!(
        found,
        [
            vk::PhysicalDeviceVulkan11Features::STRUCTURE_TYPE,
            vk::PhysicalDeviceVulkan12Features::STRUCTURE_TYPE,
            vk::PhysicalDeviceVulkan14Features::STRUCTURE_TYPE,
            vk::PhysicalDeviceVulkan13Features::STRUCTURE_TYPE,
        ]
    );
}

#[test]
fn features_tell_which_are_missing() {
    let wanted = vk::PhysicalDeviceVulkan14Features::default()
        .host_image_copy(true)
        .maintenance5(true)
        .push_descriptor(true);
    let offered = vk::PhysicalDeviceVulkan14Features::default().maintenance5(true);
    let missing: Vec<_> = wanted.missing_from(&offered).collect();
    assert_eq!(missing, ["hostImageCopy", "pushDescriptor"]);
}

#[test]
fn extensions_are_found_by_their_names() {
    let mut set = vk::ExtensionSet::new();
    set.insert(vk::Extension::ExtDescriptorHeap);
    for extension in vk::Extension::ALL {
        assert_eq!(vk::Extension::from_name(extension.name()), Some(*extension));
        let is_in = *extension == vk::Extension::ExtDescriptorHeap;
        assert_eq!(set.contains(*extension), is_in);
    }
    assert_eq!(vk::Extension::from_name(c"VK_EXT_of_nobody"), None);
    assert_eq!(set.names().len(), 1);
}

#[test]
fn members_that_share_a_word_do_not_disturb_each_other() {
    let instance = vk::AccelerationStructureInstanceKHR::default()
        .mask(0xff)
        .instance_custom_index(0x12_3456)
        .flags(vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE)
        .instance_shader_binding_table_record_offset(0xab_cdef)
        .mask(0x80);
    assert_eq!(
        [instance.bits_0, instance.bits_1],
        [0x8012_3456, 0x01ab_cdef]
    );
}

#[test]
fn values_are_told_by_their_names() {
    let shown = [
        format!("{:?}", vk::Format::R8G8B8A8_UNORM),
        format!("{:?}", vk::Format::from_raw(-7)),
        format!(
            "{:?}",
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::STORAGE
        ),
        format!("{:?}", vk::ImageUsageFlags::empty()),
        vk::Result::ERROR_DEVICE_LOST.to_string(),
    ];
    assert_eq!(
        shown,
        [
            "R8G8B8A8_UNORM",
            "Format(-7)",
            "SAMPLED | STORAGE",
            "0x0",
            "device lost"
        ]
    );
}

#[test]
fn memory_is_found_by_what_is_allowed_and_wanted() {
    use vk::MemoryPropertyFlags as Properties;
    let kinds = [
        Properties::DEVICE_LOCAL,
        Properties::HOST_VISIBLE,
        Properties::HOST_VISIBLE | Properties::DEVICE_LOCAL,
    ];
    let mut memory = vk::PhysicalDeviceMemoryProperties {
        memory_type_count: kinds.len() as u32,
        ..Default::default()
    };
    for (to, kind) in memory.memory_types.iter_mut().zip(kinds) {
        to.property_flags = kind;
    }
    let cases = [
        (0b111, Properties::DEVICE_LOCAL, Some(0)),
        (0b110, Properties::DEVICE_LOCAL, Some(2)),
        (0b111, Properties::HOST_VISIBLE, Some(1)),
        (0b010, Properties::DEVICE_LOCAL, None),
        (0b1000, Properties::empty(), None),
    ];
    for (allowed, wanted, found) in cases {
        assert_eq!(memory.find_type(allowed, wanted), found);
    }
}
