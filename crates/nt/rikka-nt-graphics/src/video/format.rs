use rikka_nt_video::Depth;
use rikka_vulkan::vk;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Arrangement {
    Rgba = 1,
    TwoPlanes = 2,
    ThreePlanes = 3,
    Yuyv = 4,
    Uyvy = 5,
    Vuya = 6,
    Uyva = 7,
}

pub(super) mod part {
    pub(super) const WHOLE: u32 = 0;
    pub(super) const LUMA: u32 = 1;
    pub(in crate::video) const CHROMA: u32 = 2;
    pub(in crate::video) const YUYV: u32 = 3;
    pub(in crate::video) const UYVY: u32 = 4;
    pub(super) const VUYA: u32 = 5;
    pub(super) const UYVA: u32 = 6;
    pub(in crate::video) const BLUE: u32 = 7;
    pub(in crate::video) const RED: u32 = 8;
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Part {
    pub(super) number: u32,
    pub(crate) format: vk::Format,
    pub(crate) aspect: vk::ImageAspectFlags,
    pub(super) steps: [u32; 2],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Format {
    pub(crate) arrangement: Arrangement,
    pub(crate) depth: Depth,
    raw: vk::Format,
    pub(crate) has_alpha: bool,
}

const fn format(
    arrangement: Arrangement,
    depth: Depth,
    raw: vk::Format,
    has_alpha: bool,
) -> Format {
    Format {
        arrangement,
        depth,
        raw,
        has_alpha,
    }
}

impl Format {
    pub(crate) fn from_number(number: u32) -> Option<Self> {
        use Arrangement::{Rgba, TwoPlanes, Uyva, Vuya, Yuyv};
        use vk::Format as F;
        Some(match number {
            10 => format(Rgba, Depth::Real, F::R16G16B16A16_SFLOAT, true),
            11 => format(Rgba, Depth::Eight, F::R16G16B16A16_UNORM, true),
            24 => format(Rgba, Depth::Ten, F::A2B10G10R10_UNORM_PACK32, true),
            27..=29 => format(Rgba, Depth::Eight, F::R8G8B8A8_UNORM, true),
            87 | 90 | 91 => format(Rgba, Depth::Eight, F::B8G8R8A8_UNORM, true),
            88 | 92 | 93 => format(Rgba, Depth::Eight, F::B8G8R8A8_UNORM, false),
            100 => format(Vuya, Depth::Eight, F::R8G8B8A8_UNORM, true),
            101 => format(Uyva, Depth::Ten, F::A2B10G10R10_UNORM_PACK32, true),
            102 => format(Uyva, Depth::Sixteen, F::R16G16B16A16_UNORM, true),
            103 | 106 => format(TwoPlanes, Depth::Eight, F::R8_UNORM, false),
            104 | 105 => format(TwoPlanes, Depth::Sixteen, F::R16_UNORM, false),
            107 => format(Yuyv, Depth::Eight, F::R8G8B8A8_UNORM, false),
            108 | 109 => format(Yuyv, Depth::Sixteen, F::R16G16B16A16_UNORM, false),
            _ => return None,
        })
    }

    pub(crate) fn from_letters(number: u32) -> Option<Self> {
        use Arrangement::{Rgba, ThreePlanes, Uyvy};
        use vk::Format as F;
        Some(match &number.to_le_bytes() {
            b"NV12" => Self::from_number(103)?,
            b"P010" => Self::from_number(104)?,
            b"YUY2" => Self::from_number(107)?,
            b"AYUV" => Self::from_number(100)?,
            b"UYVY" => format(Uyvy, Depth::Eight, F::R8G8B8A8_UNORM, false),
            b"YV12" | b"IYUV" | b"I420" => format(ThreePlanes, Depth::Eight, F::R8_UNORM, false),
            _ => match number {
                21 => Self::from_number(87)?,
                22 => Self::from_number(88)?,
                23 => format(Rgba, Depth::Eight, F::R5G6B5_UNORM_PACK16, false),
                24 => format(Rgba, Depth::Eight, F::A1R5G5B5_UNORM_PACK16, false),
                25 => format(Rgba, Depth::Eight, F::A1R5G5B5_UNORM_PACK16, true),
                31 => Self::from_number(24)?,
                32 => Self::from_number(28)?,
                33 => format(Rgba, Depth::Eight, F::R8G8B8A8_UNORM, false),
                35 => format(Rgba, Depth::Ten, F::A2R10G10B10_UNORM_PACK32, true),
                36 => Self::from_number(11)?,
                113 => Self::from_number(10)?,
                _ => return None,
            },
        })
    }

    pub(super) const fn shared(self) -> [f32; 2] {
        match self.arrangement {
            Arrangement::TwoPlanes | Arrangement::ThreePlanes => [2.0, 2.0],
            Arrangement::Yuyv | Arrangement::Uyvy => [2.0, 1.0],
            Arrangement::Rgba | Arrangement::Vuya | Arrangement::Uyva => [1.0, 1.0],
        }
    }

    pub(super) const fn arranged(part: &Part, [a, b, c, opacity]: [f32; 4]) -> [f32; 4] {
        match part.number {
            part::LUMA => [a, 0.0, 0.0, opacity],
            part::CHROMA => [b, c, 0.0, opacity],
            part::YUYV => [a, b, a, c],
            part::UYVY => [b, a, c, a],
            part::VUYA => [c, b, a, opacity],
            part::UYVA => [b, a, c, opacity],
            part::BLUE => [b, 0.0, 0.0, opacity],
            part::RED => [c, 0.0, 0.0, opacity],
            _ => [a, b, c, opacity],
        }
    }

    pub(super) const fn is_paired(self) -> bool {
        matches!(self.arrangement, Arrangement::Yuyv | Arrangement::Uyvy)
    }

    pub(crate) const fn is_yuv(self) -> bool {
        !matches!(self.arrangement, Arrangement::Rgba)
    }

    pub(crate) fn parts(self) -> Vec<Part> {
        use vk::ImageAspectFlags as Aspect;
        let part = |number, format, aspect, steps| Part {
            number,
            format,
            aspect,
            steps,
        };
        let whole = |number, steps| vec![part(number, self.raw, Aspect::COLOR, steps)];
        match self.arrangement {
            Arrangement::Rgba => whole(part::WHOLE, [1, 1]),
            Arrangement::Yuyv => whole(part::YUYV, [2, 1]),
            Arrangement::Uyvy => whole(part::UYVY, [2, 1]),
            Arrangement::Vuya => whole(part::VUYA, [1, 1]),
            Arrangement::Uyva => whole(part::UYVA, [1, 1]),
            Arrangement::TwoPlanes => {
                let both = if self.raw == vk::Format::R8_UNORM {
                    vk::Format::R8G8_UNORM
                } else {
                    vk::Format::R16G16_UNORM
                };
                vec![
                    part(part::LUMA, self.raw, Aspect::PLANE_0, [1, 1]),
                    part(part::CHROMA, both, Aspect::PLANE_1, [2, 2]),
                ]
            }
            Arrangement::ThreePlanes => vec![
                part(part::LUMA, self.raw, Aspect::PLANE_0, [1, 1]),
                part(part::BLUE, self.raw, Aspect::PLANE_1, [2, 2]),
                part(part::RED, self.raw, Aspect::PLANE_2, [2, 2]),
            ],
        }
    }
}

mod support {
    pub(super) const SAMPLES: u32 = 0x1;
    pub(super) const RENDERS: u32 = 0x2;
    pub(super) const IS_DECODED: u32 = 0x20;
    pub(super) const IS_DRAWN: u32 = 0x40;
    pub(super) const IS_READ: u32 = 0x80;
    pub(super) const IS_WRITABLE: u32 = 0x200;
}

pub(crate) fn format_support(number: u32) -> Option<u32> {
    use support::{IS_DECODED, IS_DRAWN, IS_READ, IS_WRITABLE, RENDERS, SAMPLES};
    let format = Format::from_number(number).filter(|format| format.is_yuv())?;
    let is_decoded = matches!(number, 103 | 104 | 106);
    let decoded = if is_decoded { IS_DECODED } else { 0 };
    let format = match format.arrangement {
        Arrangement::TwoPlanes => RENDERS,
        _ => 0,
    };
    Some(SAMPLES | IS_WRITABLE | IS_DRAWN | IS_READ | decoded | format)
}

pub(crate) fn processed(number: u32) -> u32 {
    if Format::from_number(number).is_some() {
        support::IS_DRAWN | support::IS_READ
    } else {
        0
    }
}
