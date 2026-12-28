mod device;

use std::collections::BTreeSet;
use std::path::Path;

use ash::vk;
use rikka_android_textures::Compressed;

use crate::device::Device;

const COLUMNS: u32 = 16;

fn pixel_bytes(format: vk::Format) -> u32 {
    match format {
        vk::Format::R16_UNORM | vk::Format::R16_SNORM => 2,
        _ => 4,
    }
}

fn values(format: vk::Format, bytes: &[u8]) -> Vec<i32> {
    let pairs = bytes.chunks_exact(2).map(|pair| [pair[0], pair[1]]);
    match format {
        vk::Format::R8G8B8A8_UNORM | vk::Format::R8G8B8A8_SRGB => {
            bytes.iter().map(|byte| i32::from(*byte)).collect()
        }
        vk::Format::R16_SNORM | vk::Format::R16G16_SNORM => {
            pairs.map(|pair| i16::from_le_bytes(pair).into()).collect()
        }
        _ => pairs.map(|pair| u16::from_le_bytes(pair).into()).collect(),
    }
}

/// Each file holds blocks, and the pixels another decoder makes of them:
/// `astcenc` 5.7.1 and `etcdec` 1.0.
fn check(format: vk::Format, name: &str, tolerance: i32) {
    let compressed = Compressed::of(format).unwrap();
    let (width, height) = compressed.block;
    let file = Path::new("tests/data").join(name).with_extension("bin");
    let data = std::fs::read(file).unwrap();
    let block_pixels = width * height * pixel_bytes(compressed.plain);
    let count = data.len() as u32 / (compressed.bytes + block_pixels);
    let extent = (COLUMNS * width, count / COLUMNS * height);
    let (blocks, pixels) = data.split_at((count * compressed.bytes) as usize);

    let decoded = Device::new().decoded(compressed, extent, blocks);
    let expected = values(compressed.plain, pixels);
    let decoded = values(compressed.plain, &decoded);
    assert_eq!(expected.len(), decoded.len());
    let channels = expected.len() / (extent.0 * extent.1) as usize;
    let place = |value: usize| {
        let pixel = (value / channels) as u32;
        let (x, y) = (pixel % extent.0, pixel / extent.0);
        let block = y / height * COLUMNS + x / width;
        (block, (x % width, y % height))
    };
    let wrong: Vec<_> = (0..expected.len())
        .filter(|at| (expected[*at] - decoded[*at]).abs() > tolerance)
        .collect();
    let Some(first) = wrong.first() else {
        return;
    };
    let wrong_blocks: BTreeSet<_> = wrong.iter().map(|value| place(*value).0).collect();
    let (block, texel) = place(*first);
    let start = (block * compressed.bytes) as usize;
    let pixel = first / channels * channels..(first / channels + 1) * channels;
    panic!(
        "{name}: {} of {count} blocks differ, first {:02x?} at {texel:?}: \
         expected {:?}, decoded {:?}",
        wrong_blocks.len(),
        &blocks[start..start + compressed.bytes as usize],
        &expected[pixel.clone()],
        &decoded[pixel],
    );
}

#[test]
fn astc_is_decoded() {
    for (format, name) in [
        (vk::Format::ASTC_4X4_UNORM_BLOCK, "astc_4x4"),
        (vk::Format::ASTC_5X4_UNORM_BLOCK, "astc_5x4"),
        (vk::Format::ASTC_5X5_UNORM_BLOCK, "astc_5x5"),
        (vk::Format::ASTC_6X5_UNORM_BLOCK, "astc_6x5"),
        (vk::Format::ASTC_6X6_UNORM_BLOCK, "astc_6x6"),
        (vk::Format::ASTC_6X6_SRGB_BLOCK, "astc_6x6_srgb"),
        (vk::Format::ASTC_8X5_UNORM_BLOCK, "astc_8x5"),
        (vk::Format::ASTC_8X6_UNORM_BLOCK, "astc_8x6"),
        (vk::Format::ASTC_8X8_UNORM_BLOCK, "astc_8x8"),
        (vk::Format::ASTC_10X5_UNORM_BLOCK, "astc_10x5"),
        (vk::Format::ASTC_10X6_UNORM_BLOCK, "astc_10x6"),
        (vk::Format::ASTC_10X8_UNORM_BLOCK, "astc_10x8"),
        (vk::Format::ASTC_10X10_UNORM_BLOCK, "astc_10x10"),
        (vk::Format::ASTC_12X10_UNORM_BLOCK, "astc_12x10"),
        (vk::Format::ASTC_12X12_UNORM_BLOCK, "astc_12x12"),
    ] {
        check(format, name, 1);
    }
}

#[test]
fn etc_is_decoded() {
    for (format, name, tolerance) in [
        (vk::Format::ETC2_R8G8B8_UNORM_BLOCK, "etc2_rgb", 0),
        (vk::Format::ETC2_R8G8B8_SRGB_BLOCK, "etc2_rgb", 0),
        (vk::Format::ETC2_R8G8B8A1_UNORM_BLOCK, "etc2_rgb_a1", 0),
        (vk::Format::ETC2_R8G8B8A8_UNORM_BLOCK, "etc2_rgba", 0),
        (vk::Format::EAC_R11_UNORM_BLOCK, "eac_r11", 17),
        (vk::Format::EAC_R11G11_UNORM_BLOCK, "eac_rg11", 17),
        (vk::Format::EAC_R11_SNORM_BLOCK, "eac_r11_signed", 17),
        (vk::Format::EAC_R11G11_SNORM_BLOCK, "eac_rg11_signed", 17),
    ] {
        check(format, name, tolerance);
    }
}

#[test]
fn only_formats_of_phones_are_compressed() {
    for format in [
        vk::Format::R8G8B8A8_UNORM,
        vk::Format::BC7_SRGB_BLOCK,
        vk::Format::UNDEFINED,
    ] {
        assert_eq!(Compressed::of(format), None);
    }
    let srgb = Compressed::of(vk::Format::ASTC_12X10_SRGB_BLOCK).unwrap();
    assert_eq!(
        (srgb.block, srgb.plain),
        ((12, 10), vk::Format::R8G8B8A8_SRGB)
    );
}
