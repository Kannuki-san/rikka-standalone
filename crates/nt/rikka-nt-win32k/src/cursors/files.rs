use std::cmp::Reverse;

use rikka_nt_image::{FlatImage, Resources};

use crate::geometry::Point;

const POINTER_KIND: u16 = 2;
const POINTER_RESOURCE: u16 = 1;
const POINTER_GROUP_RESOURCE: u16 = 12;
const DEFAULT_STEP_TIME: u32 = 10;

#[derive(Clone, Debug)]
pub(super) struct Picture {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) hotspot: Point,
    pub(super) pixels: Vec<u32>,
    pub(super) mask: Vec<bool>,
}

#[derive(Clone, Debug)]
pub(super) struct Animation {
    pub(super) frames: Vec<Picture>,
    pub(super) steps: Vec<(u32, u32)>,
}

fn short(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn best(offers: impl Iterator<Item = (i32, u16)>, wanted: i32) -> Option<usize> {
    offers
        .enumerate()
        .min_by_key(|(_, (width, bits))| (width.abs_diff(wanted), Reverse(*width), Reverse(*bits)))
        .map(|(index, _)| index)
}

fn icon_width(width: u8) -> i32 {
    match width {
        0 => 256,
        width => width.into(),
    }
}

const GROUP_ENTRY_LEN: usize = 14;

fn group<'a>(
    resources: &Resources<'a>,
    kind: u16,
    name: u16,
) -> Option<Vec<&'a [u8; GROUP_ENTRY_LEN]>> {
    let group = resources.find(kind, Some(name))?;
    let entries = group.get(6..)?.as_chunks().0.iter();
    Some(entries.take(short(group, 4)?.into()).collect())
}

impl Animation {
    pub(super) fn from_file(bytes: &[u8], size: i32) -> Option<Self> {
        if bytes.starts_with(b"RIFF") {
            Self::from_animated(bytes, size)
        } else {
            Picture::from_file(bytes, size).map(Self::from)
        }
    }

    pub(super) fn from_module(image: &FlatImage, name: u16, size: i32) -> Option<Self> {
        let resources = Resources::of(image.bytes(), image.headers())?;
        let entries = group(&resources, POINTER_GROUP_RESOURCE, name)?;
        let offers = entries.iter().map(|entry| {
            let [width, bits] = [0, 6].map(|at| short(&entry[..], at).unwrap_or_default());
            (i32::from(width), bits)
        });
        let entry = entries[best(offers, size)?];
        let data = resources.find(POINTER_RESOURCE, Some(short(&entry[..], 12)?))?;
        let hotspot = Point {
            x: short(data, 0)?.into(),
            y: short(data, 2)?.into(),
        };
        Picture::from_bitmap(data.get(4..)?, hotspot).map(Self::from)
    }

    pub(super) fn icon_from_module(image: &FlatImage, name: u16, size: i32) -> Option<Self> {
        const ICON_RESOURCE: u16 = 3;
        const ICON_GROUP_RESOURCE: u16 = 14;
        let resources = Resources::of(image.bytes(), image.headers())?;
        let entries = group(&resources, ICON_GROUP_RESOURCE, name)?;
        let offers = entries.iter().map(|entry| {
            (
                icon_width(entry[0]),
                short(&entry[..], 6).unwrap_or_default(),
            )
        });
        let entry = entries[best(offers, size)?];
        let data = resources.find(ICON_RESOURCE, Some(short(&entry[..], 12)?))?;
        let mut picture = Picture::from_bitmap(data, Point::default())?;
        picture.hotspot = Point {
            x: picture.width / 2,
            y: picture.height / 2,
        };
        Some(picture.into())
    }

    fn from_animated(bytes: &[u8], size: i32) -> Option<Self> {
        const FORM_LEN: usize = 12;
        const LIST_KIND_LEN: usize = 4;
        let mut frames = Vec::new();
        let mut order = None;
        let mut times = None;
        let mut step_count = 0;
        let mut time = DEFAULT_STEP_TIME;
        let numbers = |data: &[u8]| {
            { data.as_chunks().0.iter() }
                .map(|bytes| u32::from_le_bytes(*bytes))
                .collect::<Vec<_>>()
        };
        for (kind, data) in chunks(bytes.get(FORM_LEN..)?) {
            match kind {
                b"anih" => {
                    step_count = long(data, 8)?;
                    time = long(data, 28)?;
                }
                b"rate" => times = Some(numbers(data)),
                b"seq " => order = Some(numbers(data)),
                b"LIST" if data.starts_with(b"fram") => {
                    frames.extend(
                        chunks(&data[LIST_KIND_LEN..])
                            .filter(|(kind, _)| *kind == b"icon")
                            .filter_map(|(_, data)| Picture::from_file(data, size)),
                    );
                }
                _ => {}
            }
        }
        let steps = (0..step_count.min(0x1000))
            .map(|step| {
                let of = |list: &Option<Vec<u32>>| list.as_ref()?.get(step as usize).copied();
                (of(&order).unwrap_or(step), of(&times).unwrap_or(time))
            })
            .filter(|(frame, _)| (*frame as usize) < frames.len())
            .collect();
        (!frames.is_empty()).then_some(Self { frames, steps })
    }
}

impl From<Picture> for Animation {
    fn from(picture: Picture) -> Self {
        Self {
            frames: vec![picture],
            steps: Vec::new(),
        }
    }
}

fn chunks(mut rest: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        const HEADER_LEN: usize = 8;
        let kind = rest.first_chunk::<4>()?;
        let len = long(rest, 4)? as usize;
        let data = rest.get(HEADER_LEN..HEADER_LEN.checked_add(len)?)?;
        rest = rest
            .get(HEADER_LEN + len.next_multiple_of(2)..)
            .unwrap_or_default();
        Some((kind, data))
    })
}

impl Picture {
    fn from_file(bytes: &[u8], size: i32) -> Option<Self> {
        const ENTRY_LEN: usize = 16;
        let is_pointer = short(bytes, 2)? == POINTER_KIND;
        let entries = bytes
            .get(6..)?
            .as_chunks::<ENTRY_LEN>()
            .0
            .iter()
            .take(short(bytes, 4)?.into())
            .collect::<Vec<_>>();
        let offers = entries.iter().map(|entry| (icon_width(entry[0]), 0));
        let entry = entries[best(offers, size)?];
        let hotspot = if is_pointer {
            Point {
                x: short(entry, 4)?.into(),
                y: short(entry, 6)?.into(),
            }
        } else {
            Point::default()
        };
        let start = long(entry, 12)? as usize;
        let data = bytes.get(start..start.checked_add(long(entry, 8)? as usize)?)?;
        Self::from_bitmap(data, hotspot)
    }

    fn from_bitmap(bytes: &[u8], hotspot: Point) -> Option<Self> {
        const SIZE_LIMIT: u32 = 1024;
        if bytes.starts_with(b"\x89PNG") {
            return Self::from_png(bytes, hotspot);
        }
        let header_len = long(bytes, 0)? as usize;
        let (width, height) = (long(bytes, 4)?, long(bytes, 8)? / 2);
        if !(1..=SIZE_LIMIT).contains(&width) || !(1..=SIZE_LIMIT).contains(&height) {
            return None;
        }
        let bits = usize::from(short(bytes, 14)?);
        let color_count = match (bits, long(bytes, 32)? as usize) {
            (1 | 4 | 8, 0) => 1 << bits,
            (1 | 4 | 8, used) => used,
            (24 | 32, _) => 0,
            _ => return None,
        };
        let (width, height) = (width as usize, height as usize);
        let colors = bytes.get(header_len..)?;
        let rows = colors.get(color_count * 4..)?;
        let stride = |bits: usize| (width * bits).div_ceil(32) * 4;
        let (color_stride, mask_stride) = (stride(bits), stride(1));
        let masks = rows.get(color_stride * height..)?;
        let bit = |rows: &[u8], start: usize, x: usize, bits: usize| {
            let byte = rows.get(start + x * bits / 8).copied().unwrap_or_default();
            usize::from(byte >> (8 - bits - x * bits % 8)) & ((1 << bits) - 1)
        };
        let mut pixels = Vec::with_capacity(width * height);
        let mut mask = Vec::with_capacity(width * height);
        for y in (0..height).rev() {
            for x in 0..width {
                let start = y * color_stride;
                pixels.push(match bits {
                    32 => long(rows, start + x * 4)?,
                    24 => {
                        let at = rows.get(start + x * 3..start + x * 3 + 3)?;
                        u32::from_le_bytes([at[0], at[1], at[2], 0])
                    }
                    _ => long(colors, bit(rows, start, x, bits) * 4)? & 0xff_ffff,
                });
                mask.push(bit(masks, y * mask_stride, x, 1) != 0);
            }
        }
        Some(Self {
            width: width as i32,
            height: height as i32,
            hotspot,
            pixels,
            mask,
        })
    }

    fn from_png(bytes: &[u8], hotspot: Point) -> Option<Self> {
        let limits = rikka_png::Limits {
            max_width: 1024,
            max_height: 1024,
            max_bytes: 1 << 24,
        };
        let mut samples = Vec::new();
        let (width, height) = rikka_png::Decoder::new()
            .rgba8(bytes, &limits, &mut samples)
            .ok()?;
        let pixels = samples
            .as_chunks()
            .0
            .iter()
            .map(|&[red, green, blue, alpha]| u32::from_le_bytes([blue, green, red, alpha]))
            .collect::<Vec<_>>();
        Some(Self {
            width: width as i32,
            height: height as i32,
            hotspot,
            mask: pixels.iter().map(|pixel| pixel >> 24 == 0).collect(),
            pixels,
        })
    }
}
