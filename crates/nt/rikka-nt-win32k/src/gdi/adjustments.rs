use std::sync::Arc;

use rikka_nt_kernel::subsystem::{User, set_last_error};
use rikka_nt_measures::color::Adjustment;

use super::dc::attributes;
use super::table::{Bitmap, Brush, GdiObject};
use super::{gdi, session};
use crate::geometry::Point;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;

fn fail(error: u32) -> bool {
    set_last_error(error);
    false
}

pub(crate) fn color(dc: u32, to: User<Adjustment>) -> bool {
    let Some(dc) = gdi().and_then(|gdi| gdi.dc(dc)) else {
        return fail(ERROR_INVALID_HANDLE);
    };
    let adjustment = dc.lock().settings.adjustment;
    write_adjustment(to, adjustment)
}

fn write_adjustment(to: User<Adjustment>, adjustment: Adjustment) -> bool {
    let bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::from_ref(&adjustment).cast::<u8>(),
            size_of::<Adjustment>(),
        )
    };
    to.cast::<u8>().write_all(bytes).is_ok() || fail(ERROR_INVALID_PARAMETER)
}

pub(crate) fn set_color(dc: u32, from: User<Adjustment>) -> bool {
    let Some(dc) = gdi().and_then(|gdi| gdi.dc(dc)) else {
        return fail(ERROR_INVALID_HANDLE);
    };
    let Ok(words) = from.cast::<[u16; 12]>().read() else {
        return fail(ERROR_INVALID_PARAMETER);
    };
    let adjustment: Adjustment = unsafe { std::mem::transmute(words) };
    if !adjustment.is_valid() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    dc.lock().settings.adjustment = adjustment;
    true
}

pub(crate) fn create_space(from: User<u8>) -> u32 {
    const SIGNATURE: u32 = 0x5053_4f43;
    const VERSION: u32 = 0x400;
    const LEN: usize = 0x24c;
    let begins_right = from
        .cast::<[u32; 2]>()
        .read()
        .is_ok_and(|words| words == [SIGNATURE, VERSION]);
    let space = from.read_all(LEN).ok().filter(|_| begins_right);
    let Some((gdi, space)) = gdi().zip(space) else {
        fail(ERROR_INVALID_PARAMETER);
        return 0;
    };
    gdi.insert(GdiObject::ColorSpace(Arc::new(space)), 0)
}

pub(crate) fn delete_space(space: u32) -> bool {
    let known = gdi().filter(|gdi| matches!(gdi.get(space), Some(GdiObject::ColorSpace(_))));
    known.is_some_and(|gdi| gdi.remove(space)) || fail(ERROR_INVALID_HANDLE)
}

pub(crate) fn select_space(dc: u32, space: u32) -> bool {
    let Some(gdi) = gdi() else {
        return false;
    };
    let is_space = matches!(gdi.get(space), Some(GdiObject::ColorSpace(_)));
    match gdi.dc(dc).filter(|_| is_space) {
        Some(dc) => {
            dc.lock().settings.color_space = space;
            true
        }
        None => fail(ERROR_INVALID_HANDLE),
    }
}

pub(crate) fn space_of_bitmap(_bitmap: u32) -> u32 {
    0
}

fn change_bitmap<T>(handle: u32, change: impl FnOnce(&mut Bitmap) -> T) -> Option<T> {
    let gdi = gdi()?;
    let Some(GdiObject::Bitmap(mut bitmap)) = gdi.get(handle) else {
        fail(ERROR_INVALID_HANDLE);
        return None;
    };
    let answer = change(&mut bitmap);
    gdi.replace(handle, GdiObject::Bitmap(bitmap));
    Some(answer)
}

pub(crate) fn bitmap_size(bitmap: u32, to: User<Point>) -> bool {
    change_bitmap(bitmap, |bitmap| bitmap.measured).is_some_and(|size| to.write(size).is_ok())
}

pub(crate) fn set_bitmap_size(bitmap: u32, x: i32, y: i32, to: User<Point>) -> bool {
    let before = change_bitmap(bitmap, |bitmap| {
        std::mem::replace(&mut bitmap.measured, Point { x, y })
    });
    before.is_some_and(|before| to.is_null() || to.write(before).is_ok())
}

pub(crate) fn justify_text(dc: u32, extra: i32, count: i32) -> bool {
    let Some(dc) = gdi().and_then(|gdi| gdi.dc(dc)) else {
        return fail(ERROR_INVALID_HANDLE);
    };
    let address = dc.lock().attributes;
    let at = |offset: usize| User::<i32>::new(address + offset as u64);
    at(attributes::BREAK_EXTRA).write(extra).is_ok()
        && at(attributes::BREAK_COUNT).write(count).is_ok()
}

pub(crate) fn pattern_of(brush: u32, usage: User<u32>) -> u32 {
    const COLORS_ARE_COLORS: u32 = 0;
    let Some(gdi) = gdi() else {
        return 0;
    };
    let pattern = match gdi.get(brush) {
        Some(GdiObject::Brush(Brush::Pattern(surface))) => Some(surface),
        Some(GdiObject::Pen(pen)) => match pen.extended.map(|extended| extended.brush) {
            Some(Brush::Pattern(surface)) => Some(surface),
            _ => None,
        },
        _ => None,
    };
    let Some(surface) = pattern else {
        return 0;
    };
    if usage.write(COLORS_ARE_COLORS).is_err() {
        return 0;
    }
    let bounds = surface.lock().bounds();
    let bitmap = Bitmap {
        bounds,
        surface,
        is_section: false,
        measured: Point::default(),
    };
    gdi.insert(GdiObject::Bitmap(bitmap), 0)
}

pub(crate) fn list(dc: u32, kind: u32, len: u32, to: User<[u32; 4]>) -> u32 {
    const PENS: u32 = 1;
    const BRUSHES: u32 = 2;
    const HATCHES: u32 = 6;
    const HATCHED: u32 = 2;
    const SOLID_LINES: u32 = 5;
    const COLORS: [u32; 16] = [
        0x00_0000, 0x00_0080, 0x00_8000, 0x00_8080, 0x80_0000, 0x80_0080, 0x80_8000, 0xc0_c0c0,
        0x80_8080, 0x00_00ff, 0x00_ff00, 0x00_ffff, 0xff_0000, 0xff_00ff, 0xff_ff00, 0xff_ffff,
    ];
    const FAILED: u32 = 0;
    if gdi().and_then(|gdi| gdi.dc(dc)).is_none() {
        fail(ERROR_INVALID_HANDLE);
        return FAILED;
    }
    let objects: Vec<[u32; 4]> = match kind {
        PENS => (0..SOLID_LINES)
            .flat_map(|style| COLORS.map(|color| [style, 1, 0, color]))
            .collect(),
        BRUSHES => {
            let solid = COLORS.map(|color| [0, color, 0, 0]);
            let hatched =
                (0..HATCHES).flat_map(|hatch| COLORS.map(|color| [HATCHED, color, hatch, 0]));
            solid.into_iter().chain(hatched).collect()
        }
        _ => return FAILED,
    };
    if to.is_null() {
        return objects.len() as u32;
    }
    let room = (len as usize / size_of::<[u32; 4]>()).min(objects.len());
    match to.write_all(&objects[..room]) {
        Ok(()) => room as u32,
        Err(_) => FAILED,
    }
}

pub(crate) fn choose_format(dc: u32, format: i32) -> bool {
    const ERROR_INVALID_PIXEL_FORMAT: u32 = 2000;
    let Some(session) = session() else {
        return false;
    };
    let Some(target) = session.gdi.dc(dc).map(|dc| dc.lock().target) else {
        return fail(ERROR_INVALID_HANDLE);
    };
    if format < 1 {
        return fail(ERROR_INVALID_PIXEL_FORMAT);
    }
    let super::dc::Target::Window { handle, .. } = target else {
        return true;
    };
    let mut windows = session.windows.lock();
    let Some(window) = windows.get_mut(handle) else {
        return false;
    };
    let known = *window.pixel_format.get_or_insert(format);
    drop(windows);
    known == format || fail(ERROR_INVALID_PIXEL_FORMAT)
}

pub(crate) fn describe_format(dc: u32, _format: i32, _len: u32, _to: User<u8>) -> i32 {
    if gdi().and_then(|gdi| gdi.dc(dc)).is_none() {
        fail(ERROR_INVALID_HANDLE);
    }
    0
}

pub(crate) fn swap_buffers(dc: u32) -> bool {
    gdi().and_then(|gdi| gdi.dc(dc)).is_some() || fail(ERROR_INVALID_HANDLE)
}

pub(crate) fn scale(dc: u32) -> bool {
    gdi().and_then(|gdi| gdi.dc(dc)).is_some() || fail(ERROR_INVALID_HANDLE)
}
