use ash::vk;

/// A compressed format, and the plain ones that stand in for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Compressed {
    /// How many pixels a block is wide and high.
    pub block: (u32, u32),
    /// How many bytes a block takes.
    pub bytes: u32,
    /// What an image is made of that holds the pixels.
    pub plain: vk::Format,
    /// What the pixels are written as.
    pub(crate) store: vk::Format,
    pub(crate) kernel: Kernel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kernel {
    Astc {
        width: u32,
        height: u32,
        is_srgb: bool,
    },
    Etc {
        kind: u32,
    },
}

const OPAQUE: u32 = 0;
const PUNCHED: u32 = 1;
const WITH_ALPHA: u32 = 2;
const RED: u32 = 3;
const RED_GREEN: u32 = 4;
const SIGNED_RED: u32 = 5;
const SIGNED_RED_GREEN: u32 = 6;

const ASTC: [(vk::Format, u32, u32); 14] = [
    (vk::Format::ASTC_4X4_UNORM_BLOCK, 4, 4),
    (vk::Format::ASTC_5X4_UNORM_BLOCK, 5, 4),
    (vk::Format::ASTC_5X5_UNORM_BLOCK, 5, 5),
    (vk::Format::ASTC_6X5_UNORM_BLOCK, 6, 5),
    (vk::Format::ASTC_6X6_UNORM_BLOCK, 6, 6),
    (vk::Format::ASTC_8X5_UNORM_BLOCK, 8, 5),
    (vk::Format::ASTC_8X6_UNORM_BLOCK, 8, 6),
    (vk::Format::ASTC_8X8_UNORM_BLOCK, 8, 8),
    (vk::Format::ASTC_10X5_UNORM_BLOCK, 10, 5),
    (vk::Format::ASTC_10X6_UNORM_BLOCK, 10, 6),
    (vk::Format::ASTC_10X8_UNORM_BLOCK, 10, 8),
    (vk::Format::ASTC_10X10_UNORM_BLOCK, 10, 10),
    (vk::Format::ASTC_12X10_UNORM_BLOCK, 12, 10),
    (vk::Format::ASTC_12X12_UNORM_BLOCK, 12, 12),
];

fn color(is_srgb: bool) -> vk::Format {
    match is_srgb {
        true => vk::Format::R8G8B8A8_SRGB,
        false => vk::Format::R8G8B8A8_UNORM,
    }
}

impl Compressed {
    /// Whether a format is one of those of ETC2 or EAC, and which.
    #[must_use]
    pub fn etc(format: vk::Format) -> Option<Self> {
        let (kind, bytes, plain, store) = match format {
            vk::Format::ETC2_R8G8B8_UNORM_BLOCK => (OPAQUE, 8, color(false), color(false)),
            vk::Format::ETC2_R8G8B8_SRGB_BLOCK => (OPAQUE, 8, color(true), color(false)),
            vk::Format::ETC2_R8G8B8A1_UNORM_BLOCK => (PUNCHED, 8, color(false), color(false)),
            vk::Format::ETC2_R8G8B8A1_SRGB_BLOCK => (PUNCHED, 8, color(true), color(false)),
            vk::Format::ETC2_R8G8B8A8_UNORM_BLOCK => (WITH_ALPHA, 16, color(false), color(false)),
            vk::Format::ETC2_R8G8B8A8_SRGB_BLOCK => (WITH_ALPHA, 16, color(true), color(false)),
            vk::Format::EAC_R11_UNORM_BLOCK => {
                (RED, 8, vk::Format::R16_UNORM, vk::Format::R16_UNORM)
            }
            vk::Format::EAC_R11G11_UNORM_BLOCK => (
                RED_GREEN,
                16,
                vk::Format::R16G16_UNORM,
                vk::Format::R16G16_UNORM,
            ),
            vk::Format::EAC_R11_SNORM_BLOCK => {
                (SIGNED_RED, 8, vk::Format::R16_SNORM, vk::Format::R16_SNORM)
            }
            vk::Format::EAC_R11G11_SNORM_BLOCK => (
                SIGNED_RED_GREEN,
                16,
                vk::Format::R16G16_SNORM,
                vk::Format::R16G16_SNORM,
            ),
            _ => return None,
        };
        Some(Self {
            block: (4, 4),
            bytes,
            plain,
            store,
            kernel: Kernel::Etc { kind },
        })
    }

    /// Whether a format is one of those of ASTC without high range, and which.
    #[must_use]
    pub fn astc(format: vk::Format) -> Option<Self> {
        const BYTES: u32 = 16;
        ASTC.iter().find_map(|(plain, width, height)| {
            let is_srgb = match format.as_raw() - plain.as_raw() {
                0 => false,
                1 => true,
                _ => return None,
            };
            Some(Self {
                block: (*width, *height),
                bytes: BYTES,
                plain: color(is_srgb),
                store: color(false),
                kernel: Kernel::Astc {
                    width: *width,
                    height: *height,
                    is_srgb,
                },
            })
        })
    }

    /// Whether a format is any of those, and which.
    #[must_use]
    pub fn of(format: vk::Format) -> Option<Self> {
        Self::etc(format).or_else(|| Self::astc(format))
    }
}
