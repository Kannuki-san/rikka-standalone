use std::sync::Arc;

use rikka_nt_kernel::subsystem::User;
use rikka_nt_measures::halftone::cube;
use rikka_nt_shared::Mutex;

use super::gdi;
use super::surface::Format;
use super::table::{Gdi, GdiObject};

const MOST_COLORS: usize = 256;

type Colors = Arc<Mutex<Vec<u32>>>;

fn colors_of(gdi: &Gdi, palette: u32) -> Option<Colors> {
    match gdi.get(palette)? {
        GdiObject::Palette(colors) => Some(colors),
        _ => None,
    }
}

fn insert(colors: Vec<u32>) -> u32 {
    gdi().map_or(0, |gdi| {
        gdi.insert(GdiObject::Palette(Arc::new(Mutex::new(colors))), 0)
    })
}

pub(crate) fn create(description: User<u32>, count: u32) -> u32 {
    let entries = description.byte_offset(4);
    match entries.read_all((count as usize).min(MOST_COLORS)) {
        Ok(colors) => insert(colors),
        Err(_) => 0,
    }
}

pub(crate) fn create_halftone(_dc: u32) -> u32 {
    const STEPS: u32 = 6;
    const STEP: u32 = 0x33;
    let level = |index: u32| index % STEPS * STEP;
    let colors = (0..STEPS.pow(3))
        .map(|index| level(index) | level(index / STEPS) << 8 | level(index / STEPS.pow(2)) << 16);
    insert(colors.collect())
}

mod action {
    pub(super) const ANIMATE: u32 = 0;
    pub(super) const SET: u32 = 1;
    pub(super) const GET: u32 = 2;
    pub(super) const GET_TABLE: u32 = 4;
    pub(super) const SET_TABLE: u32 = 5;
}

pub(crate) fn exchange(
    handle: u32,
    start: u32,
    count: u32,
    entries: User<u32>,
    action: u32,
    _is_inward: bool,
) -> u32 {
    let Some(gdi) = gdi() else {
        return 0;
    };
    let start = start as usize;
    match action {
        action::GET => {
            let Some(colors) = colors_of(gdi, handle) else {
                return 0;
            };
            let colors = colors.lock();
            if entries.is_null() {
                return colors.len() as u32;
            }
            let end = colors.len().min(start + count as usize);
            let shown = colors.get(start..end).unwrap_or_default();
            match entries.write_all(shown) {
                Ok(()) => shown.len() as u32,
                Err(_) => 0,
            }
        }
        action::SET | action::ANIMATE => {
            let (Some(colors), Ok(given)) =
                (colors_of(gdi, handle), entries.read_all(count as usize))
            else {
                return 0;
            };
            let mut colors = colors.lock();
            let mut done = 0;
            for (slot, color) in colors.iter_mut().skip(start).zip(given) {
                *slot = color;
                done += 1;
            }
            done
        }
        action::GET_TABLE | action::SET_TABLE => {
            exchange_table(gdi, handle, start, count as usize, entries, action)
        }
        action => {
            tracing::debug!(action, "unknown use of palette");
            0
        }
    }
}

fn exchange_table(
    gdi: &Gdi,
    dc: u32,
    start: usize,
    count: usize,
    entries: User<u32>,
    action: u32,
) -> u32 {
    let bitmap = gdi.dc(dc).map(|dc| dc.lock().bitmap);
    let Some(GdiObject::Bitmap(bitmap)) = bitmap.and_then(|bitmap| gdi.get(bitmap)) else {
        return 0;
    };
    let mut surface = bitmap.surface.lock();
    let Format::Indexed { colors, .. } = &mut surface.format else {
        return 0;
    };
    let end = colors.len().min(start + count);
    if start >= end {
        return 0;
    }
    if action == action::GET_TABLE {
        return match entries.write_all(&colors[start..end]) {
            Ok(()) => (end - start) as u32,
            Err(_) => 0,
        };
    }
    let Ok(given) = entries.read_all(end - start) else {
        return 0;
    };
    for (slot, color) in colors[start..end].iter_mut().zip(given) {
        *slot = color & 0xff_ffff;
    }
    (end - start) as u32
}

pub(crate) fn nearest(palette: u32, color: u32) -> u32 {
    const INVALID: u32 = u32::MAX;
    let Some(colors) = gdi().and_then(|gdi| colors_of(gdi, palette)) else {
        return INVALID;
    };
    let colors = colors.lock();
    super::surface::nearest(&colors, color) as u32
}

pub(crate) fn resize(palette: u32, count: u32) -> bool {
    let colors = gdi().and_then(|gdi| colors_of(gdi, palette));
    let is_possible = (1..=1024).contains(&count);
    match colors.filter(|_| is_possible) {
        Some(colors) => {
            colors.lock().resize(count as usize, 0);
            true
        }
        None => false,
    }
}

pub(crate) fn system_use() -> u32 {
    const NO_PALETTE: u32 = 0;
    NO_PALETTE
}

impl Gdi {
    pub(crate) fn palette_of(&self, dc: u32) -> Vec<u32> {
        let palette = self.dc(dc).map(|dc| dc.lock().settings.palette);
        let colors = palette.and_then(|palette| colors_of(self, palette));
        colors.map_or_else(Vec::new, |colors| colors.lock().clone())
    }
}

fn give_colors(colors: &[[u8; 3]], to: User<[u8; 4]>) -> u32 {
    let entries: Vec<[u8; 4]> = colors
        .iter()
        .map(|[red, green, blue]| [*red, *green, *blue, 0])
        .collect();
    let is_done = to.is_null() || to.write_all(&entries).is_ok();
    if is_done { entries.len() as u32 } else { 0 }
}

pub(crate) fn dither_colors(to: User<[u8; 4]>, red: u16, green: u16, blue: u16) -> u32 {
    give_colors(&cube([6; 3], [red, green, blue]), to)
}

pub(crate) fn dither_masks(
    to: User<[u8; 4]>,
    has_masks: bool,
    _inks: u8,
    red: u16,
    green: u16,
    blue: u16,
) -> u32 {
    if has_masks {
        give_colors(&cube([8, 8, 4], [red, green, blue]), to)
    } else {
        dither_colors(to, red, green, blue)
    }
}
