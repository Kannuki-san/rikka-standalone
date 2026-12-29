use rikka_vulkan::vk;

/// How the numbers of a picture stand for colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorSpace {
    #[default]
    Srgb,
    /// Light itself with the primaries of sRGB, where 1 is 80 nits and more is
    /// brighter.
    ScRgb,
    /// The primaries of BT.2020 with the curve of SMPTE ST 2084.
    Hdr10,
}

impl ColorSpace {
    /// The number of the space as `DXGI_COLOR_SPACE_TYPE`.
    pub const HDR10: u32 = 12;

    pub(crate) fn of(number: u32, format: vk::Format) -> Self {
        match format {
            vk::Format::R16G16B16A16_SFLOAT => Self::ScRgb,
            vk::Format::A2B10G10R10_UNORM_PACK32 if number == Self::HDR10 => Self::Hdr10,
            _ => Self::Srgb,
        }
    }

    pub(crate) fn format(self) -> (vk::Format, [u32; 2]) {
        const XRGB8888: u32 = 0x3432_5258;
        const ARGB8888: u32 = 0x3432_5241;
        const XBGR16161616F: u32 = 0x4834_4258;
        const ABGR16161616F: u32 = 0x4834_4241;
        const XBGR2101010: u32 = 0x3033_4258;
        const ABGR2101010: u32 = 0x3033_4241;
        match self {
            Self::Srgb => (vk::Format::B8G8R8A8_UNORM, [XRGB8888, ARGB8888]),
            Self::ScRgb => (
                vk::Format::R16G16B16A16_SFLOAT,
                [XBGR16161616F, ABGR16161616F],
            ),
            Self::Hdr10 => (
                vk::Format::A2B10G10R10_UNORM_PACK32,
                [XBGR2101010, ABGR2101010],
            ),
        }
    }
}

/// The screen a picture was made on, `DXGI_HDR_METADATA_HDR10`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mastering {
    /// Red, green, blue and white in 1/50000.
    pub primaries: [[u16; 2]; 4],
    /// In nits.
    pub brightest: u32,
    /// In 1/10000 nits.
    pub darkest: u32,
    /// The brightest pixel and the brightest picture there are, in nits.
    pub brightest_pixel: u16,
    pub brightest_picture: u16,
}

/// The colours of a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Coloring {
    pub space: ColorSpace,
    pub mastering: Option<Mastering>,
}

/// How bright a screen gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Whether it shows more than white of usual pictures.
    pub is_high: bool,
    /// In nits, as the next ones.
    pub darkest: f32,
    pub brightest: f32,
    /// When all of it is as bright.
    pub brightest_all_over: f32,
    /// What white of usual pictures is.
    pub white: f32,
    /// Red, green, blue and white.
    pub primaries: [[f32; 2]; 4],
}

impl Light {
    /// A usual screen.
    pub const USUAL: Self = Self {
        is_high: false,
        darkest: 0.5,
        brightest: 270.0,
        brightest_all_over: 270.0,
        white: 80.0,
        primaries: [[0.64, 0.33], [0.3, 0.6], [0.15, 0.06], [0.3127, 0.329]],
    };
}
