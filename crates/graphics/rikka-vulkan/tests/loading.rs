use std::ffi::{CStr, c_void};
use std::ptr::null;

use rikka_vulkan::DeviceCommands;

fn found(known: &[&CStr]) -> Option<usize> {
    let commands = DeviceCommands::load(|name| {
        let at = known.iter().position(|known| *known == name);
        at.map_or(null(), |at| (at + 1) as *const c_void)
    });
    let count = known.len();
    let address = commands.get_buffer_device_address as usize;
    (1..=count).contains(&address).then(|| address - 1)
}

#[test]
fn a_command_is_found_by_the_first_of_its_names() {
    const CURRENT: &CStr = c"vkGetBufferDeviceAddress";
    const OF_MANY: &CStr = c"vkGetBufferDeviceAddressEXT";
    const OF_KHRONOS: &CStr = c"vkGetBufferDeviceAddressKHR";
    let cases: [(&[&CStr], Option<usize>); 5] = [
        (&[CURRENT], Some(0)),
        (&[OF_KHRONOS], Some(0)),
        (&[OF_KHRONOS, CURRENT], Some(1)),
        (&[OF_KHRONOS, OF_MANY], Some(1)),
        (&[c"vkGetBufferOpaqueCaptureAddress"], None),
    ];
    for (known, expected) in cases {
        assert_eq!(found(known), expected, "{known:?}");
    }
}
