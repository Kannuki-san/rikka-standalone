use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, host_path};
use rikka_nt_measures::font::{Slopes, extended_metrics};

use super::font::{LogFont, fonts};
use super::gdi;
use super::objects::bytes_of;
use super::typography::{glyph_indices, measure};
use super::writing::text_out;
use crate::geometry::{Point, Rect};

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Placement {
    len: u32,
    padding: u32,
    text: u64,
    order: u64,
    advances: u64,
    carets: u64,
    classes: u64,
    glyphs: u64,
    count: u32,
    fitting: i32,
}

unsafe impl Plain for Placement {}

pub(crate) fn place(
    dc: u32,
    text: User<u16>,
    count: u32,
    limit: i32,
    results: User<Placement>,
    flags: u32,
) -> u32 {
    const HAS_LIMIT: u32 = 0x0010_0000;
    const LATIN: u8 = 1;
    let given = match results.given().map(User::read) {
        Some(Ok(given)) => Some(given),
        Some(Err(_)) => return 0,
        None => None,
    };
    let count = given.map_or(count, |given| count.min(given.count));
    let Ok(units) = text.read_all(count as usize) else {
        return 0;
    };
    let Some((widths, height)) = measure(dc, &units) else {
        return 0;
    };
    let limit = if flags & HAS_LIMIT != 0 {
        limit
    } else {
        i32::MAX
    };
    let mut ends = widths.iter().scan(0, |at, width| {
        *at += width;
        Some(*at)
    });
    let shown = ends.by_ref().take_while(|end| *end <= limit).count();
    let widths = &widths[..shown];
    let size = packed(widths.iter().sum(), height);
    let Some(mut placement) = given else {
        return size;
    };
    let starts: Vec<i32> = widths
        .iter()
        .scan(0, |at, width| Some(std::mem::replace(at, *at + width)))
        .collect();
    let order: Vec<u32> = (0..shown as u32).collect();
    let is_written = put(placement.text, &units[..shown])
        && put(placement.order, &order)
        && put(placement.advances, widths)
        && put(placement.carets, &starts)
        && put(placement.classes, &vec![LATIN; shown]);
    let glyphs = User::new(placement.glyphs);
    let has_glyphs =
        glyphs.is_null() || glyph_indices(dc, text, shown as u32, glyphs, 0) == shown as u32;
    placement.count = shown as u32;
    placement.fitting = shown as i32;
    if is_written && has_glyphs && results.write(placement).is_ok() {
        size
    } else {
        0
    }
}

fn put<T: Plain>(at: u64, values: &[T]) -> bool {
    at == 0 || User::new(at).write_all(values).is_ok()
}

fn packed(width: i32, height: i32) -> u32 {
    u32::from(width as u16) | u32::from(height as u16) << 16
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Label {
    at: Point,
    count: u32,
    padding: u32,
    text: u64,
    options: u32,
    area: Rect,
    more_padding: u32,
    advances: u64,
}

unsafe impl Plain for Label {}

pub(crate) fn write_all(dc: u32, labels: User<Label>, count: u32, code_page: u32) -> bool {
    const USES_AREA: u32 = 0x0002 | 0x0004;
    const AREA_AT: usize = std::mem::offset_of!(Label, area);
    (0..count as usize).all(|index| {
        let at = labels.at(index);
        let Ok(label) = at.read() else {
            return false;
        };
        let area = if label.options & USES_AREA != 0 {
            at.cast::<u8>().byte_offset(AREA_AT).cast()
        } else {
            User::new(0)
        };
        text_out(
            dc,
            label.at.x,
            label.at.y,
            label.options,
            area,
            User::new(label.text),
            label.count,
            User::new(label.advances),
            code_page,
        )
    })
}

pub(crate) fn glyphs(
    dc: u32,
    text: User<u16>,
    count: u32,
    to: User<u16>,
    flags: u32,
    _is_subset: bool,
) -> u32 {
    glyph_indices(dc, text, count, to, flags)
}

pub(crate) fn width_table() -> i32 {
    const FAILED: i32 = -1;
    FAILED
}

pub(crate) fn extended(dc: u32, to: User<[u16; 26]>) -> bool {
    let Some(font) = gdi().and_then(|gdi| gdi.selected_font(dc)) else {
        return false;
    };
    let slopes = Slopes {
        height: font.height(),
        units_per_em: font.units_per_em(),
        dots_per_inch: 96,
        kerning_pairs: font.kerning().len(),
    };
    let table = |tag: &[u8; 4]| font.table(*tag).unwrap_or_default();
    let metrics = extended_metrics(slopes, table(b"OS/2"), table(b"post"));
    to.write(metrics.map(i16::cast_unsigned)).is_ok()
}

pub(crate) fn identity(
    dc: u32,
    to: User<[u32; 2]>,
    axes: User<u32>,
    axes_len: User<u32>,
    base: User<u32>,
    flags: User<u32>,
) -> bool {
    let Some(font) = gdi().and_then(|gdi| gdi.selected_font(dc)) else {
        return false;
    };
    let Some((_, data)) = font.file() else {
        return false;
    };
    let sum = rikka_nt_measures::font::file_sum(data);
    let written = |at: User<u32>, value: u32| at.is_null() || at.write(value).is_ok();
    let _ = axes;
    to.write([sum, 0]).is_ok() && written(axes_len, 0) && written(base, 0) && written(flags, 0)
}

pub(crate) fn describe_file(
    names: User<u16>,
    len: u32,
    _count: u32,
    room: u32,
    needed: User<u32>,
    to: User<u8>,
    what: u32,
) -> bool {
    const COUNT: u32 = 0;
    const NAMES: u32 = 1;
    const FONTS: u32 = 2;
    let Ok(units) = names.read_all(len as usize) else {
        return false;
    };
    let name = String::from_utf16_lossy(&units);
    let name = name.split('\0').next().unwrap_or_default();
    let faces = fonts().faces_of(&host_path(name));
    if faces.is_empty() {
        return false;
    }
    let bytes = match what {
        COUNT => (faces.len() as u32).to_le_bytes().to_vec(),
        NAMES => {
            let names: Vec<&str> = faces.iter().map(|face| face.names[0].as_str()).collect();
            let text = format!("{} (TrueType)", names.join(" & "));
            text.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        }
        FONTS => faces
            .iter()
            .flat_map(|face| {
                let mut font = LogFont::new(face.design_height(), face.family());
                font.weight = face.weight.into();
                font.is_italic = face.is_italic.into();
                bytes_of(font)
            })
            .collect(),
        _ => return false,
    };
    if needed.write(bytes.len() as u32).is_err() {
        return false;
    }
    to.is_null() || room as usize >= bytes.len() && to.write_all(&bytes).is_ok()
}
