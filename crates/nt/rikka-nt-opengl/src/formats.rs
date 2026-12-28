use std::sync::OnceLock;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::allocate_static;

use crate::egl::{Object, display, token};
use crate::host::{DESCRIBE_FORMAT, enter};
use crate::pbuffer;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Format {
    pub(crate) configuration: Object,
    pub(crate) colors: [i32; 4],
    pub(crate) depth: i32,
    pub(crate) stencil: i32,
    pub(crate) samples: i32,
    pub(crate) is_float: bool,
    pub(crate) is_double: bool,
}

impl Format {
    pub(crate) fn color_bits(&self) -> i32 {
        self.colors.iter().sum()
    }
}

fn rank(format: &Format) -> (bool, bool, i32, bool, i32, i32) {
    const USUAL_COLORS: [i32; 4] = [8, 8, 8, 8];
    const USUAL_DEPTH: i32 = 24;
    const USUAL_STENCIL: i32 = 8;
    (
        !format.is_double,
        format.is_float,
        format.samples,
        format.colors != USUAL_COLORS,
        (format.depth - USUAL_DEPTH).abs(),
        (format.stencil - USUAL_STENCIL).abs(),
    )
}

pub(crate) fn all() -> &'static [Format] {
    static ALL: OnceLock<Vec<Format>> = OnceLock::new();
    ALL.get_or_init(|| {
        let Some(display) = display() else {
            return Vec::new();
        };
        let mut formats: Vec<Format> = Vec::new();
        for configuration in display.configurations() {
            let get = |attribute| display.attribute(configuration, attribute);
            let draws = get(token::SURFACE_TYPE) & token::PBUFFER_BIT != 0
                && get(token::RENDERABLE_TYPE) & token::OPENGL_BIT != 0;
            let format = Format {
                configuration,
                colors: [
                    token::RED_SIZE,
                    token::GREEN_SIZE,
                    token::BLUE_SIZE,
                    token::ALPHA_SIZE,
                ]
                .map(get),
                depth: get(token::DEPTH_SIZE),
                stencil: get(token::STENCIL_SIZE),
                samples: get(token::SAMPLES),
                is_float: get(token::COLOR_COMPONENT_TYPE) > token::COMPONENT_FIXED,
                is_double: true,
            };
            let is_known = formats.iter().any(|known| {
                (
                    known.colors,
                    known.depth,
                    known.stencil,
                    known.samples,
                    known.is_float,
                ) == (
                    format.colors,
                    format.depth,
                    format.stencil,
                    format.samples,
                    format.is_float,
                )
            });
            if draws && format.colors[..3].iter().all(|bits| *bits >= 8) && !is_known {
                formats.push(format);
            }
        }
        let single = formats.iter().map(|format| Format {
            is_double: false,
            ..*format
        });
        let mut formats: Vec<_> = formats.iter().copied().chain(single).collect();
        formats.sort_by_key(rank);
        formats
    })
}

pub(crate) fn get(number: i32) -> Option<&'static Format> {
    all().get(usize::try_from(number).ok()?.checked_sub(1)?)
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct Descriptor {
    len: u16,
    version: u16,
    flags: u32,
    kind: u8,
    color_bits: u8,
    colors: [u8; 8],
    accumulation: [u8; 5],
    depth: u8,
    stencil: u8,
    auxiliary: u8,
    layer: u8,
    reserved: u8,
    masks: [u32; 3],
}

unsafe impl Plain for Descriptor {}

impl Descriptor {
    pub(crate) const LEN: usize = 40;
}

const _: () = assert!(size_of::<Descriptor>() == Descriptor::LEN);

mod flag {
    pub(super) const DOUBLE: u32 = 0x0001;
    pub(super) const STEREO: u32 = 0x0002;
    pub(super) const TO_WINDOW: u32 = 0x0004;
    pub(super) const TO_BITMAP: u32 = 0x0008;
    pub(super) const GDI: u32 = 0x0010;
    pub(super) const OPENGL: u32 = 0x0020;
    pub(super) const NEEDS_PALETTE: u32 = 0x0080;
    pub(super) const NEEDS_SYSTEM_PALETTE: u32 = 0x0100;
    pub(super) const EXCHANGES: u32 = 0x0200;
    pub(super) const COPIES: u32 = 0x0400;
    pub(super) const SWAPS_LAYERS: u32 = 0x0800;
    pub(super) const GENERIC_ACCELERATED: u32 = 0x1000;
    pub(super) const COMPOSED: u32 = 0x8000;
}

impl From<&Format> for Descriptor {
    fn from(format: &Format) -> Self {
        let [red, green, blue, alpha] = format.colors.map(|bits| bits as u8);
        let swaps = if format.is_double {
            flag::DOUBLE | flag::COPIES
        } else {
            0
        };
        Self {
            len: Self::LEN as u16,
            version: 1,
            flags: flag::TO_WINDOW | flag::OPENGL | flag::COMPOSED | swaps,
            color_bits: format.color_bits() as u8,
            colors: [
                red,
                blue + green,
                green,
                blue,
                blue,
                0,
                alpha,
                if alpha == 0 { 0 } else { red + green + blue },
            ],
            depth: format.depth as u8,
            stencil: format.stencil as u8,
            ..Self::default()
        }
    }
}

pub(crate) mod attribute {
    pub(crate) const FORMAT_COUNT: i32 = 0x2000;
    pub(crate) const TO_WINDOW: i32 = 0x2001;
    pub(crate) const TO_BITMAP: i32 = 0x2002;
    pub(crate) const ACCELERATION: i32 = 0x2003;
    pub(crate) const NEEDS_PALETTE: i32 = 0x2004;
    pub(crate) const NEEDS_SYSTEM_PALETTE: i32 = 0x2005;
    pub(crate) const SWAPS_LAYERS: i32 = 0x2006;
    pub(crate) const SWAP_METHOD: i32 = 0x2007;
    pub(crate) const OVERLAYS: i32 = 0x2008;
    pub(crate) const SHARES_ACCUMULATION: i32 = 0x200e;
    pub(crate) const GDI: i32 = 0x200f;
    pub(crate) const OPENGL: i32 = 0x2010;
    pub(crate) const DOUBLE: i32 = 0x2011;
    pub(crate) const STEREO: i32 = 0x2012;
    pub(crate) const PIXEL_TYPE: i32 = 0x2013;
    pub(crate) const COLOR_BITS: i32 = 0x2014;
    pub(crate) const RED_BITS: i32 = 0x2015;
    pub(crate) const GREEN_BITS: i32 = 0x2017;
    pub(crate) const BLUE_BITS: i32 = 0x2019;
    pub(crate) const ALPHA_BITS: i32 = 0x201b;
    pub(crate) const ALPHA_SHIFT: i32 = 0x201c;
    pub(crate) const ACCUMULATION_BITS: i32 = 0x201d;
    pub(crate) const ACCUMULATION_ALPHA_BITS: i32 = 0x2021;
    pub(crate) const DEPTH_BITS: i32 = 0x2022;
    pub(crate) const STENCIL_BITS: i32 = 0x2023;
    pub(crate) const AUXILIARY: i32 = 0x2024;
    pub(crate) const TO_PBUFFER: i32 = 0x202d;
    pub(crate) const PBUFFER_PIXELS: i32 = 0x202e;
    pub(crate) const PBUFFER_WIDTH: i32 = 0x202f;
    pub(crate) const PBUFFER_HEIGHT: i32 = 0x2030;
    pub(crate) const TRANSPARENT_RED: i32 = 0x2037;
    pub(crate) const TRANSPARENT_INDEX: i32 = 0x203b;
    pub(crate) const SAMPLE_BUFFERS: i32 = 0x2041;
    pub(crate) const SAMPLES: i32 = 0x2042;
    pub(crate) const SRGB: i32 = 0x20a9;
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Described {
    descriptor: Descriptor,
    accelerated: Option<&'static Format>,
}

impl From<&'static Format> for Described {
    fn from(format: &'static Format) -> Self {
        Self {
            descriptor: format.into(),
            accelerated: Some(format),
        }
    }
}

impl Described {
    pub(crate) fn find(dc: u64, number: i32) -> Option<Self> {
        if let Some(format) = get(number) {
            return Some(format.into());
        }
        let index = usize::try_from(number).ok()?.checked_sub(all().len() + 1)?;
        Some(Self {
            descriptor: *generic(dc).get(index)?,
            accelerated: None,
        })
    }

    fn acceleration(&self) -> i32 {
        const NONE: i32 = 0x2025;
        const GENERIC: i32 = 0x2026;
        const FULL: i32 = 0x2027;
        if self.accelerated.is_some() {
            FULL
        } else if self.descriptor.flags & flag::GENERIC_ACCELERATED != 0 {
            GENERIC
        } else {
            NONE
        }
    }

    fn swap_method(&self) -> i32 {
        const EXCHANGE: i32 = 0x2028;
        const COPY: i32 = 0x2029;
        const UNDEFINED: i32 = 0x202a;
        if self.descriptor.flags & flag::COPIES != 0 {
            COPY
        } else if self.descriptor.flags & flag::EXCHANGES != 0 {
            EXCHANGE
        } else {
            UNDEFINED
        }
    }

    fn pixel_type(&self) -> i32 {
        const RGBA: i32 = 0x202b;
        const COLOR_INDEX: i32 = 0x202c;
        const RGBA_FLOAT: i32 = 0x21a0;
        if self.accelerated.is_some_and(|format| format.is_float) {
            RGBA_FLOAT
        } else if self.descriptor.kind == 0 {
            RGBA
        } else {
            COLOR_INDEX
        }
    }

    pub(crate) fn attribute(&self, name: i32) -> Option<i32> {
        use attribute as is;
        let descriptor = &self.descriptor;
        let has = |flag: u32| i32::from(descriptor.flags & flag != 0);
        let samples = self.accelerated.map_or(0, |format| format.samples);
        let pbuffer = |index: usize| {
            self.accelerated
                .map_or(0, |format| pbuffer::limits(format)[index])
        };
        Some(match name {
            is::TO_WINDOW => has(flag::TO_WINDOW),
            is::TO_BITMAP => has(flag::TO_BITMAP),
            is::ACCELERATION => self.acceleration(),
            is::NEEDS_PALETTE => has(flag::NEEDS_PALETTE),
            is::NEEDS_SYSTEM_PALETTE => has(flag::NEEDS_SYSTEM_PALETTE),
            is::SWAPS_LAYERS => has(flag::SWAPS_LAYERS),
            is::SWAP_METHOD => self.swap_method(),
            is::OVERLAYS..=is::SHARES_ACCUMULATION => 0,
            is::GDI => has(flag::GDI),
            is::OPENGL => has(flag::OPENGL),
            is::DOUBLE => has(flag::DOUBLE),
            is::STEREO => has(flag::STEREO),
            is::PIXEL_TYPE => self.pixel_type(),
            is::COLOR_BITS => descriptor.color_bits.into(),
            is::RED_BITS..=is::ALPHA_SHIFT => {
                descriptor.colors[(name - is::RED_BITS) as usize].into()
            }
            is::ACCUMULATION_BITS..=is::ACCUMULATION_ALPHA_BITS => {
                descriptor.accumulation[(name - is::ACCUMULATION_BITS) as usize].into()
            }
            is::DEPTH_BITS => descriptor.depth.into(),
            is::STENCIL_BITS => descriptor.stencil.into(),
            is::AUXILIARY => descriptor.auxiliary.into(),
            is::TO_PBUFFER => i32::from(self.accelerated.is_some()),
            is::PBUFFER_WIDTH => pbuffer(0),
            is::PBUFFER_HEIGHT => pbuffer(1),
            is::PBUFFER_PIXELS => pbuffer(2),
            is::TRANSPARENT_RED..=is::TRANSPARENT_INDEX => 0,
            is::SAMPLE_BUFFERS => i32::from(samples > 1),
            is::SAMPLES => samples,
            is::SRGB => {
                let takes_srgb = |format: &Format| format.colors[..3] == [8; 3];
                i32::from(self.accelerated.is_some_and(takes_srgb))
            }
            _ => return None,
        })
    }
}

pub(crate) fn count(dc: u64) -> i32 {
    (all().len() + generic(dc).len()) as i32
}

fn generic(dc: u64) -> &'static [Descriptor] {
    static GENERIC: OnceLock<Vec<Descriptor>> = OnceLock::new();
    if let Some(known) = GENERIC.get() {
        return known;
    }
    let found = ask_generic(dc);
    if found.is_empty() {
        return &[];
    }
    GENERIC.get_or_init(|| found)
}

fn ask_generic(dc: u64) -> Vec<Descriptor> {
    const WORDS: usize = Descriptor::LEN / size_of::<u64>();
    let Ok(room) = allocate_static(&[0; WORDS]) else {
        return Vec::new();
    };
    let ask = |number: i32| {
        let arguments = [dc, number as u64, Descriptor::LEN as u64, room];
        enter(DESCRIBE_FORMAT, &arguments) as i32
    };
    let first = all().len() as i32 + 1;
    (first..=ask(1))
        .take_while(|number| ask(*number) != 0)
        .map(|_| unsafe { (room as *const Descriptor).read_unaligned() })
        .collect()
}
