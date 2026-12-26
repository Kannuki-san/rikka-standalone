use ash::vk::native::{
    StdVideoDecodeAV1ReferenceInfo, StdVideoDecodeH264ReferenceInfo,
    StdVideoDecodeH265ReferenceInfo,
};

use crate::bitstream::{Bitstream, Slicing};
use crate::{av1, h264, hevc, vp9};

/// What a decoder of Direct3D can be made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profile {
    H264,
    HevcMain,
    HevcMain10,
    Vp9,
    Vp9Deep,
    Av1,
}

impl Profile {
    pub const ALL: [Self; 6] = [
        Self::H264,
        Self::HevcMain,
        Self::HevcMain10,
        Self::Vp9,
        Self::Vp9Deep,
        Self::Av1,
    ];

    /// The number programs know the profile by.
    #[must_use]
    pub const fn identifier(self) -> [u8; 16] {
        match self {
            Self::H264 => identifier(
                0x1b81_be68,
                0xa0c7,
                0x11d3,
                [0xb9, 0x84, 0x00, 0xc0, 0x4f, 0x2e, 0x73, 0xc5],
            ),
            Self::HevcMain => identifier(
                0x5b11_d51b,
                0x2f4c,
                0x4452,
                [0xbc, 0xc3, 0x09, 0xf2, 0xa1, 0x16, 0x0c, 0xc0],
            ),
            Self::HevcMain10 => identifier(
                0x107a_f0e0,
                0xef1a,
                0x4d19,
                [0xab, 0xa8, 0x67, 0xa1, 0x63, 0x07, 0x3d, 0x13],
            ),
            Self::Vp9 => identifier(
                0x4637_07f8,
                0xa1d0,
                0x4585,
                [0x87, 0x6d, 0x83, 0xaa, 0x6d, 0x60, 0xb8, 0x9e],
            ),
            Self::Vp9Deep => identifier(
                0xa4c7_49ef,
                0x6ecf,
                0x48aa,
                [0x84, 0x48, 0x50, 0xa7, 0xa1, 0x16, 0x5f, 0xf7],
            ),
            Self::Av1 => identifier(
                0xb8be_4ccb,
                0xcf53,
                0x46ba,
                [0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a],
            ),
        }
    }

    /// The profile a program names, by one of the numbers it has.
    #[must_use]
    pub fn from_identifier(identifier: &[u8; 16]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.identifier() == *identifier)
    }

    /// Whether its samples can have more than eight bits.
    #[must_use]
    pub const fn is_deep(self) -> bool {
        matches!(self, Self::HevcMain10 | Self::Vp9Deep)
    }

    /// How a program tells where slices lie, by the configuration it chose:
    /// `ConfigBitstreamRaw`.
    #[must_use]
    pub const fn slicing(self, raw: u32) -> Slicing {
        const LONG: u32 = 1;
        match self {
            Self::H264 if raw == LONG => Slicing::LONG,
            Self::Av1 => Slicing::Tiles,
            _ => Slicing::SHORT,
        }
    }
}

const fn identifier(first: u32, second: u16, third: u16, rest: [u8; 8]) -> [u8; 16] {
    let ([a, b, c, d], [e, f], [g, h]) = (
        first.to_le_bytes(),
        second.to_le_bytes(),
        third.to_le_bytes(),
    );
    let [i, j, k, l, m, n, o, p] = rest;
    [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]
}

/// What a decoder has to know of a picture others refer to.
#[derive(Clone, Copy, Debug)]
pub enum Info {
    H264(StdVideoDecodeH264ReferenceInfo),
    Hevc(StdVideoDecodeH265ReferenceInfo),
    Vp9,
    Av1(StdVideoDecodeAV1ReferenceInfo),
}

/// A picture decoded before, by the surface it is on.
#[derive(Clone, Copy, Debug)]
pub struct Reference {
    pub surface: u8,
    pub info: Info,
}

/// What Vulkan wants to know of a picture besides, which has room for
/// everything its pointers are to point to.
#[derive(Clone, Debug)]
pub enum Parameters {
    H264(Box<h264::Parameters>),
    Hevc(Box<hevc::Parameters>),
    Vp9(Box<vp9::Parameters>),
    Av1(Box<av1::Parameters>),
}

/// A picture to decode.
#[derive(Clone, Debug)]
pub struct Picture {
    /// The surface later pictures refer to it by.
    pub surface: u8,
    pub size: [u32; 2],
    /// Everything later pictures may refer to, or this one does.
    pub references: Vec<Reference>,
    /// What to remember of it for later pictures.
    pub info: Info,
    pub parameters: Parameters,
}

/// What a decoder remembers of the picture on a surface.
pub type Known<'a> = &'a dyn Fn(u8) -> Option<Info>;

/// What a program hands over for a picture.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub parameters: &'a [u8],
    pub matrices: Option<&'a [u8]>,
    pub bitstream: &'a Bitstream,
}

impl Picture {
    /// Reads what a program says of a picture, unless there is too little of
    /// it or it is of a kind that cannot be decoded.
    #[must_use]
    pub fn read(profile: Profile, request: Request<'_>, known: Known<'_>) -> Option<Self> {
        match profile {
            Profile::H264 => h264::read(request),
            Profile::HevcMain | Profile::HevcMain10 => hevc::read(request),
            Profile::Vp9 | Profile::Vp9Deep => vp9::read(request),
            Profile::Av1 => av1::read(request, known),
        }
    }

    /// Whether what comes out differs from what later pictures refer to.
    #[must_use]
    pub fn changes_output(&self) -> bool {
        matches!(&self.parameters, Parameters::Av1(parameters) if parameters.grain.is_some())
    }
}

pub(crate) trait Blank: Sized {
    fn blank() -> Self;
}

macro_rules! blank {
    ($($name:ident),* $(,)?) => {
        $(
            impl crate::picture::Blank for ash::vk::native::$name {
                fn blank() -> Self {
                    unsafe { std::mem::zeroed() }
                }
            }
        )*
    };
}

pub(crate) use blank;
