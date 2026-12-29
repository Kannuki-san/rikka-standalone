use std::sync::LazyLock;

use rikka_nt_abi::flags_of;
use rikka_vulkan::vk::{self, Format as F, FormatFeatureFlags2 as Feature};

use crate::gpu::{Format, Gpu, Layout};

pub(super) mod number {
    pub(crate) const X8R8G8B8: u32 = 22;
    pub(crate) const R5G6B5: u32 = 23;
    pub(crate) const VERTICES: u32 = 100;
    pub(crate) const DATA: std::ops::RangeInclusive<u32> = 150..=158;
    pub(crate) const NONE: u32 = four("NULL");
    pub(crate) const BLANK: u32 = four("BLNK");
    pub(crate) const ALPHA_TO_COVERAGE: u32 = four("ATOC");
    pub(crate) const READABLE_DEPTH: u32 = four("INTZ");

    pub(crate) const fn four(name: &str) -> u32 {
        let name = name.as_bytes();
        u32::from_le_bytes([name[0], name[1], name[2], name[3]])
    }
}

use number::four;

mod operation {
    pub(super) const TEXTURE: u32 = 0x1;
    pub(super) const VOLUME: u32 = 0x2;
    pub(super) const CUBE: u32 = 0x4;
    pub(super) const TARGET: u32 = 0x8;
    pub(super) const SAME_FORMAT_TARGET: u32 = 0x10;
    pub(super) const DEPTH: u32 = 0x40;
    pub(super) const DEPTH_WITH_ANY_TARGET: u32 = 0x80;
    pub(super) const SAME_FORMAT_BUT_ALPHA: u32 = 0x100;
    pub(super) const DISPLAY: u32 = 0x400;
    pub(super) const ACCELERATED: u32 = 0x800;
    pub(super) const CONVERTS: u32 = 0x2000;
    pub(super) const PLAIN: u32 = 0x4000;
    pub(super) const SRGB_READ: u32 = 0x8000;
    pub(super) const BUMP: u32 = 0x1_0000;
    pub(super) const NO_FILTER: u32 = 0x4_0000;
    pub(super) const TELLS_BITS: u32 = 0x1000;
    pub(super) const HAS_ARGB: u32 = 0x8_0000;
    pub(super) const SRGB_WRITE: u32 = 0x10_0000;
    pub(super) const NO_BLEND: u32 = 0x20_0000;
    pub(super) const MAKES_LEVELS: u32 = 0x40_0000;
    pub(super) const VERTEX_TEXTURE: u32 = 0x80_0000;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    R,
    G,
    B,
    A,
    Zero,
    One,
}

impl Part {
    const fn swizzle(self) -> vk::ComponentSwizzle {
        match self {
            Self::R => vk::ComponentSwizzle::R,
            Self::G => vk::ComponentSwizzle::G,
            Self::B => vk::ComponentSwizzle::B,
            Self::A => vk::ComponentSwizzle::A,
            Self::Zero => vk::ComponentSwizzle::ZERO,
            Self::One => vk::ComponentSwizzle::ONE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Argb,
    Color,
    Compressed,
    Bump,
    Depth,
    Video,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LegacyFormat {
    pub(super) number: u32,
    pub(super) plain: Format,
    pub(super) srgb: Option<F>,
    parts: [Part; 4],
    family: Family,
}

use Part::{A, B, G, One, R, Zero};

const RGBA: [Part; 4] = [R, G, B, A];
const RGB1: [Part; 4] = [R, G, B, One];
const RG11: [Part; 4] = [R, G, One, One];
const R111: [Part; 4] = [R, One, One, One];
const RRRR: [Part; 4] = [R, R, R, R];

const fn color(
    number: u32,
    raw: F,
    srgb: Option<F>,
    len: u32,
    parts: [Part; 4],
    family: Family,
) -> LegacyFormat {
    LegacyFormat {
        number,
        plain: Format {
            raw,
            len,
            block: 1,
            layout: Layout::Whole,
        },
        srgb,
        parts,
        family,
    }
}

const fn block(number: u32, raw: F, srgb: Option<F>, len: u32, parts: [Part; 4]) -> LegacyFormat {
    LegacyFormat {
        number,
        plain: Format {
            raw,
            len,
            block: 4,
            layout: Layout::Whole,
        },
        srgb,
        parts,
        family: Family::Compressed,
    }
}

const fn video(number: u32, raw: F, len: u32, layout: Layout) -> LegacyFormat {
    let format = color(number, raw, None, len, RGBA, Family::Video);
    LegacyFormat {
        plain: Format {
            layout,
            ..format.plain
        },
        ..format
    }
}

const fn three_planes(name: &str, is_red_first: bool) -> LegacyFormat {
    let layout = Layout::ThreePlanes { is_red_first };
    video(four(name), F::G8_B8_R8_3PLANE_420_UNORM, 1, layout)
}

const fn depth(number: u32, raw: F, len: u32) -> LegacyFormat {
    color(number, raw, None, len, RRRR, Family::Depth)
}

const BC1: (F, Option<F>) = (F::BC1_RGBA_UNORM_BLOCK, Some(F::BC1_RGBA_SRGB_BLOCK));
const BC2: (F, Option<F>) = (F::BC2_UNORM_BLOCK, Some(F::BC2_SRGB_BLOCK));
const BC3: (F, Option<F>) = (F::BC3_UNORM_BLOCK, Some(F::BC3_SRGB_BLOCK));
const BGRA_SRGB: Option<F> = Some(F::B8G8R8A8_SRGB);
const RGBA_SRGB: Option<F> = Some(F::R8G8B8A8_SRGB);
const DEPTH_24: F = F::D24_UNORM_S8_UINT;

static BLANK: LegacyFormat = color(
    number::BLANK,
    F::R8_UNORM,
    None,
    1,
    [Zero, Zero, Zero, One],
    Family::Color,
);

const FORMATS: [LegacyFormat; 49] = [
    color(21, F::B8G8R8A8_UNORM, BGRA_SRGB, 4, RGBA, Family::Argb),
    color(22, F::B8G8R8A8_UNORM, BGRA_SRGB, 4, RGB1, Family::Argb),
    color(23, F::R5G6B5_UNORM_PACK16, None, 2, RGB1, Family::Argb),
    color(24, F::A1R5G5B5_UNORM_PACK16, None, 2, RGB1, Family::Argb),
    color(25, F::A1R5G5B5_UNORM_PACK16, None, 2, RGBA, Family::Argb),
    color(26, F::A4R4G4B4_UNORM_PACK16, None, 2, RGBA, Family::Color),
    color(28, F::A8_UNORM, None, 1, RGBA, Family::Color),
    color(30, F::A4R4G4B4_UNORM_PACK16, None, 2, RGB1, Family::Color),
    color(
        31,
        F::A2B10G10R10_UNORM_PACK32,
        None,
        4,
        RGBA,
        Family::Color,
    ),
    color(32, F::R8G8B8A8_UNORM, RGBA_SRGB, 4, RGBA, Family::Color),
    color(33, F::R8G8B8A8_UNORM, RGBA_SRGB, 4, RGB1, Family::Color),
    color(34, F::R16G16_UNORM, None, 4, RG11, Family::Color),
    color(35, F::A2R10G10B10_UNORM_PACK32, None, 4, RGBA, Family::Argb),
    color(36, F::R16G16B16A16_UNORM, None, 8, RGBA, Family::Color),
    color(
        50,
        F::R8_UNORM,
        Some(F::R8_SRGB),
        1,
        [R, R, R, One],
        Family::Color,
    ),
    color(
        51,
        F::R8G8_UNORM,
        Some(F::R8G8_SRGB),
        2,
        [R, R, R, G],
        Family::Color,
    ),
    color(60, F::R8G8_SNORM, None, 2, RG11, Family::Bump),
    color(63, F::R8G8B8A8_SNORM, None, 4, RGBA, Family::Bump),
    color(64, F::R16G16_SNORM, None, 4, RG11, Family::Bump),
    depth(70, F::D16_UNORM, 2),
    depth(75, DEPTH_24, 4),
    depth(77, DEPTH_24, 4),
    depth(80, F::D16_UNORM, 2),
    color(81, F::R16_UNORM, None, 2, [R, R, R, One], Family::Color),
    depth(82, F::D32_SFLOAT, 4),
    color(110, F::R16G16B16A16_SNORM, None, 8, RGBA, Family::Bump),
    color(111, F::R16_SFLOAT, None, 2, R111, Family::Color),
    color(112, F::R16G16_SFLOAT, None, 4, RG11, Family::Color),
    color(113, F::R16G16B16A16_SFLOAT, None, 8, RGBA, Family::Color),
    color(114, F::R32_SFLOAT, None, 4, R111, Family::Color),
    color(115, F::R32G32_SFLOAT, None, 8, RG11, Family::Color),
    color(116, F::R32G32B32A32_SFLOAT, None, 16, RGBA, Family::Color),
    block(four("DXT1"), BC1.0, BC1.1, 8, RGBA),
    block(four("DXT2"), BC2.0, BC2.1, 16, RGBA),
    block(four("DXT3"), BC2.0, BC2.1, 16, RGBA),
    block(four("DXT4"), BC3.0, BC3.1, 16, RGBA),
    block(four("DXT5"), BC3.0, BC3.1, 16, RGBA),
    block(
        four("ATI1"),
        F::BC4_UNORM_BLOCK,
        None,
        8,
        [R, Zero, Zero, One],
    ),
    block(four("ATI2"), F::BC5_UNORM_BLOCK, None, 16, [G, R, One, One]),
    depth(number::READABLE_DEPTH, DEPTH_24, 4),
    color(number::NONE, F::UNDEFINED, None, 4, RGBA, Family::Color),
    video(four("YUY2"), F::R8G8B8A8_UNORM, 4, Layout::Pairs),
    video(four("UYVY"), F::R8G8B8A8_UNORM, 4, Layout::Pairs),
    video(four("AYUV"), F::R8G8B8A8_UNORM, 4, Layout::Whole),
    video(four("NV12"), F::G8_B8R8_2PLANE_420_UNORM, 1, Layout::Planes),
    video(
        four("P010"),
        F::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        2,
        Layout::Planes,
    ),
    three_planes("YV12", true),
    three_planes("IYUV", false),
    three_planes("I420", false),
];

impl LegacyFormat {
    pub(super) fn all() -> &'static [Self] {
        static FITTING: LazyLock<[LegacyFormat; FORMATS.len()]> = LazyLock::new(|| {
            let gpu = Gpu::current();
            FORMATS.map(|format| LegacyFormat {
                plain: gpu.map_or(format.plain, |gpu| gpu.fit(format.plain)),
                ..format
            })
        });
        &*FITTING
    }

    pub(super) fn find(number: u32) -> Option<&'static Self> {
        Self::all()
            .iter()
            .chain([&BLANK])
            .find(|format| format.number == number)
    }

    pub(super) fn is_yuv(&self) -> bool {
        self.family == Family::Video
    }

    pub(super) fn is_depth(&self) -> bool {
        self.family == Family::Depth
    }

    pub(super) fn compares(&self) -> bool {
        self.is_depth() && self.number != number::READABLE_DEPTH
    }

    pub(super) fn is_disguised(&self) -> bool {
        [four("ATI1"), four("ATI2")].contains(&self.number)
    }

    pub(super) fn told_bits(&self) -> u32 {
        if self.is_disguised() { 8 } else { 0 }
    }

    pub(super) fn told_lens(width: u32, height: u32) -> (u32, u32) {
        let row_len = width.next_multiple_of(4);
        (row_len, row_len * height)
    }

    pub(super) fn has_alpha(&self) -> bool {
        self.parts[3] == Part::A
    }

    pub(super) fn is_nothing(&self) -> bool {
        self.number == number::NONE
    }

    pub(super) fn components(&self) -> vk::ComponentMapping {
        let [r, g, b, a] = self.parts.map(Part::swizzle);
        if self.parts == RGBA {
            return vk::ComponentMapping::default();
        }
        vk::ComponentMapping { r, g, b, a }
    }

    pub(super) fn seen(&self, is_srgb: bool) -> F {
        self.srgb.filter(|_| is_srgb).unwrap_or(self.plain.raw)
    }

    pub(super) fn operations(&self, gpu: &Gpu) -> u32 {
        use operation as o;
        if self.is_nothing() {
            return o::TARGET | o::SAME_FORMAT_TARGET;
        }
        if self.is_yuv() {
            return o::PLAIN | o::CONVERTS;
        }
        let features = |raw: F| {
            let format = Format { raw, ..self.plain };
            gpu.features_of(format).optimal_tiling_features
        };
        let own = features(self.plain.raw);
        let srgb = self.srgb.map_or(Feature::empty(), features);
        if self.is_depth() {
            const ANY: u32 = o::DEPTH | o::DEPTH_WITH_ANY_TARGET;
            return if own.contains(Feature::DEPTH_STENCIL_ATTACHMENT) {
                ANY | o::TEXTURE
            } else {
                0
            };
        }
        let is_shown = matches!(self.number, number::X8R8G8B8 | number::R5G6B5);
        let is_target = own.contains(Feature::COLOR_ATTACHMENT) && self.family != Family::Bump;
        const TARGETS: u32 = o::TARGET | o::SAME_FORMAT_TARGET | o::SAME_FORMAT_BUT_ALPHA;
        flags_of([
            (
                own.contains(Feature::SAMPLED_IMAGE),
                o::TEXTURE | o::CUBE | o::VOLUME | o::PLAIN | o::VERTEX_TEXTURE,
            ),
            (srgb.contains(Feature::SAMPLED_IMAGE), o::SRGB_READ),
            (srgb.contains(Feature::COLOR_ATTACHMENT), o::SRGB_WRITE),
            (is_target, TARGETS),
            (
                is_target && !own.contains(Feature::COLOR_ATTACHMENT_BLEND),
                o::NO_BLEND,
            ),
            (
                !own.contains(Feature::SAMPLED_IMAGE_FILTER_LINEAR),
                o::NO_FILTER,
            ),
            (
                own.contains(Feature::BLIT_SRC | Feature::BLIT_DST),
                o::MAKES_LEVELS,
            ),
            (self.is_disguised(), o::TELLS_BITS),
            (self.family == Family::Bump, o::BUMP),
            (self.family == Family::Argb, o::CONVERTS | o::HAS_ARGB),
            (is_shown, o::DISPLAY | o::ACCELERATED),
        ])
    }

    pub(super) fn sample_kinds(&self, gpu: &Gpu) -> u32 {
        const ONE_OF_ANY: u32 = 1;
        let limits = gpu.properties.limits;
        let counts = if self.is_depth() {
            limits.framebuffer_depth_sample_counts & limits.framebuffer_stencil_sample_counts
        } else {
            limits.framebuffer_color_sample_counts
        };
        let kinds = [2u32, 4, 8, 16]
            .into_iter()
            .filter(|count| counts.contains(vk::SampleCountFlags::from_raw(*count)))
            .fold(0, |all, count| all | 1 << (count - 1));
        if kinds == 0 { 0 } else { kinds | ONE_OF_ANY }
    }
}

pub(super) fn samples(kind: u32, quality: u32) -> u32 {
    const ANY: u32 = 1;
    match kind {
        0 => 1,
        ANY => 2 << quality.min(3),
        count => count.next_power_of_two(),
    }
}
