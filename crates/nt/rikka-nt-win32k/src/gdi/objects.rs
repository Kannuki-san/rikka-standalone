use std::sync::Arc;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, copy_out};
use rikka_nt_shared::Mutex;

use super::bitmaps::{describe_bitmap, duplicate};
use super::dib::{Description, Header};
use super::font::LogFont;
use super::gdi;
use super::table::{Brush, ExtendedPen, GdiObject, Pen};

pub(crate) fn create_font(
    wanted: User<LogFont>,
    _len: u32,
    _kind: u32,
    _flags: u32,
    _data: u64,
) -> u32 {
    let (Some(gdi), Ok(wanted)) = (gdi(), wanted.read()) else {
        return 0;
    };
    gdi.insert(GdiObject::Font(wanted), 0)
}

fn insert_brush(brush: Brush) -> u32 {
    gdi().map_or(0, |gdi| gdi.insert(GdiObject::Brush(brush), 0))
}

pub(crate) fn create_solid_brush(color: u32, _brush: u64) -> u32 {
    insert_brush(Brush::Solid(color & 0xff_ffff))
}

fn hatched(style: u32, color: u32) -> Option<Brush> {
    const HATCHES: [[u8; 8]; 6] = [
        [0, 0, 0, 0, 0xff, 0, 0, 0],
        [0x08; 8],
        [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01],
        [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80],
        [0x08, 0x08, 0x08, 0x08, 0xff, 0x08, 0x08, 0x08],
        [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81],
    ];
    let rows = *HATCHES.get(style as usize)?;
    Some(Brush::Hatched { rows, color })
}

fn patterned(bitmap: u32) -> Option<Brush> {
    let GdiObject::Bitmap(bitmap) = gdi()?.get(bitmap)? else {
        return None;
    };
    let copy = duplicate(&bitmap.surface.lock())?;
    Some(Brush::Pattern(Arc::new(Mutex::new(copy))))
}

pub(crate) fn create_hatch_brush(style: u32, color: u32, _is_pen: bool) -> u32 {
    hatched(style, color).map_or(0, insert_brush)
}

pub(crate) fn create_pattern_brush(bitmap: u32, _is_pen: bool, _is_small: bool) -> u32 {
    patterned(bitmap).map_or(0, insert_brush)
}

pub(crate) fn create_dib_brush(
    data: User<Header>,
    usage: u32,
    _len: u32,
    _is_small: bool,
    _is_pen: bool,
    _client: u64,
) -> u32 {
    let palette: Vec<u32> = (0..=255u32).map(|level| level * 0x01_0101).collect();
    let Ok(description) = Description::read(data, usage, &palette) else {
        return 0;
    };
    let bits = data.address() + description.bits_offset();
    if User::<u8>::new(bits).read().is_err() {
        return 0;
    }
    let Ok(picture) = description.picture_at(bits) else {
        return 0;
    };
    match duplicate(&picture) {
        Some(copy) => insert_brush(Brush::Pattern(Arc::new(Mutex::new(copy)))),
        None => 0,
    }
}

fn insert_pen(pen: Pen) -> u32 {
    gdi().map_or(0, |gdi| gdi.insert(GdiObject::Pen(pen), 0))
}

pub(crate) fn create_pen(style: u32, width: i32, color: u32, _brush: u64) -> u32 {
    insert_pen(Pen {
        style,
        width,
        color: Some(color & 0xff_ffff),
        extended: None,
    })
}

const BRUSH_SOLID: u32 = 0;
const BRUSH_NULL: u32 = 1;
const BRUSH_HATCHED: u32 = 2;
const BRUSH_PATTERN: u32 = 3;

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_extended_pen(
    style: u32,
    width: u32,
    brush_style: u32,
    color: u32,
    client_hatch: u64,
    hatch: u64,
    dash_count: u32,
    dashes: User<u32>,
    _dib_len: u32,
    _is_old: bool,
    _brush: u64,
) -> u32 {
    const MOST_DASHES: u32 = 16;
    const NULL_PEN: u32 = 5;
    if dash_count > MOST_DASHES {
        return 0;
    }
    let dashes = match dashes.given() {
        Some(dashes) => dashes.read_all(dash_count as usize).unwrap_or_default(),
        None => Vec::new(),
    };
    let color = color & 0xff_ffff;
    let brush = match brush_style {
        BRUSH_HATCHED => hatched(hatch as u32, color),
        BRUSH_PATTERN => patterned(hatch as u32),
        _ => Some(Brush::Solid(color)),
    };
    let style = if brush_style == BRUSH_NULL {
        style & !0xf | NULL_PEN
    } else {
        style
    };
    insert_pen(Pen {
        style,
        width: width as i32,
        color: Some(color),
        extended: Some(ExtendedPen {
            brush_style,
            hatch: client_hatch,
            brush: brush.unwrap_or(Brush::Solid(color)),
            dashes,
        }),
    })
}

fn describe_pen(pen: &Pen) -> Vec<u8> {
    let color = pen.color.unwrap_or_default();
    let Some(extended) = &pen.extended else {
        return bytes_of([pen.style, pen.width as u32, 0, color]);
    };
    let count = extended.dashes.len() as u32;
    let mut bytes = bytes_of([pen.style, pen.width as u32, extended.brush_style, color]);
    bytes.extend(extended.hatch.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    for dash in extended
        .dashes
        .iter()
        .chain(extended.dashes.is_empty().then_some(&0))
    {
        bytes.extend(dash.to_le_bytes());
    }
    bytes
}

pub(super) fn bytes_of<T: Plain>(value: T) -> Vec<u8> {
    crate::messages::bytes_of(&value)
}

pub(crate) fn describe(handle: u32, len: u32, to: User<u8>) -> i32 {
    const DIB_SECTION_LEN: u32 = 0x68;
    let Some(object) = gdi().and_then(|gdi| gdi.get(handle)) else {
        return 0;
    };
    let bytes = match object {
        GdiObject::Bitmap(bitmap) => describe_bitmap(&bitmap, len >= DIB_SECTION_LEN),
        GdiObject::Brush(brush) => {
            let (style, color) = match brush {
                Brush::Null => (BRUSH_NULL, 0),
                Brush::Solid(color) => (BRUSH_SOLID, color),
                Brush::OfDc => (BRUSH_SOLID, 0xff_ffff),
                Brush::Hatched { color, .. } => (BRUSH_HATCHED, color),
                Brush::Pattern(_) => (BRUSH_PATTERN, 0),
            };
            bytes_of([style, color, 0, 0])
        }
        GdiObject::Pen(pen) => describe_pen(&pen),
        GdiObject::Font(font) => {
            const NAMES_LEN: usize = 0x15c;
            const NO_AXES: [u32; 2] = [0x0800_7664, 0];
            let mut bytes = bytes_of(font);
            if !to.is_null() {
                bytes.resize(NAMES_LEN, 0);
                bytes.extend(bytes_of(NO_AXES));
            }
            bytes
        }
        GdiObject::Palette(colors) => bytes_of(colors.lock().len() as u16),
        GdiObject::ColorSpace(space) => space.to_vec(),
        GdiObject::Region(_)
        | GdiObject::Metafile(_)
        | GdiObject::Dc(_)
        | GdiObject::AttendedDc(_)
        | GdiObject::Client(_) => return 0,
    };
    if to.is_null() {
        return bytes.len() as i32;
    }
    let len = bytes.len().min(len as usize);
    match copy_out(to.address(), &bytes[..len]) {
        Ok(()) => len as i32,
        Err(_) => 0,
    }
}
