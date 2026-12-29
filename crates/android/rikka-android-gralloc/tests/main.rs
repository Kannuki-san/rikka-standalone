use rikka_android_gralloc::{BufferUsage, Description, NUMBER_COUNT, PixelFormat};

#[test]
fn numbers_survive_their_travel() {
    let description = Description {
        width: 1920,
        height: 1080,
        layers: 1,
        format: PixelFormat::RGBA_8888.0,
        fourcc: PixelFormat::RGBA_8888.fourcc().unwrap(),
        usage: 0xb00_0000_0900,
        modifier: 0x0300_0000_0060_6014,
        identity: u64::MAX,
        len: 5 << 32,
        plane_count: 2,
        planes: [(0, 7680), (4096, 256), (0, 0), (7, 8)],
        is_uncached_by_devices: true,
    };
    let numbers = description.write();
    assert_eq!(Description::read(&numbers), Some(description));
    assert_eq!(description.pixel_stride(), 1920);
    assert_eq!(Description::read(&numbers[..NUMBER_COUNT - 1]), None);
    assert_eq!(Description::read(&[0; NUMBER_COUNT]), None);
}

#[test]
fn processor_use_is_told_from_drawing() {
    for (usage, is_mapped) in [(0x100, false), (0x3, true), (0x20, true), (0xb00, false)] {
        assert_eq!(BufferUsage(usage).is_mapped(), is_mapped, "{usage:#x}");
    }
}
