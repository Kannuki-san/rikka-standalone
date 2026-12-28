use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::User;

use super::dc::{Canvas, Target};
use super::figures::{fill_runs, fill_turned};
use super::session;
use super::surface::{Paint, RasterOperation};
use super::table::Gdi;
use crate::geometry::{Point, Rect, Region};
use crate::session::Session;

pub(super) fn draw(
    dc: u32,
    paint: impl FnOnce(&'static Session, &'static Gdi, Canvas) -> bool,
) -> bool {
    let Some(session) = session() else {
        return false;
    };
    match session.gdi.canvas(session, dc) {
        Some(canvas) => paint(session, &session.gdi, canvas),
        None => session.gdi.dc(dc).is_some(),
    }
}

pub(crate) fn pat_blt(dc: u32, x: i32, y: i32, width: i32, height: i32, code: u32) -> bool {
    draw(dc, |session, gdi, canvas| {
        let rect = Rect::from_size(x, y, width, height);
        let paint = gdi.selected_brush(&canvas);
        let operation = RasterOperation::from_code(code);
        if canvas.attributes.is_turned() {
            fill_turned(session, &canvas, rect, &paint, operation);
        } else {
            canvas.fill(session, canvas.place(rect), &paint, operation);
        }
        true
    })
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct PatternRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    brush: u64,
}

unsafe impl Plain for PatternRect {}

pub(crate) fn poly_pat_blt(
    dc: u32,
    code: u32,
    rects: User<PatternRect>,
    count: u32,
    _mode: u32,
) -> bool {
    draw(dc, |session, gdi, canvas| {
        for index in 0..count as usize {
            let Ok(rect) = rects.at(index).read() else {
                return false;
            };
            let area = canvas.place(Rect::from_size(rect.x, rect.y, rect.width, rect.height));
            let paint = gdi.paint_of(&canvas, rect.brush as u32);
            canvas.fill(session, area, &paint, RasterOperation::from_code(code));
        }
        true
    })
}

pub(crate) fn set_pixel(dc: u32, x: i32, y: i32, color: u32) -> u32 {
    let drawn = draw(dc, |session, _, canvas| {
        let point = canvas.place_point(Point { x, y });
        let area = Rect::from_size(point.x, point.y, 1, 1);
        let paint = Paint::Solid(super::surface::from_color_ref(color));
        canvas.fill(session, area, &paint, RasterOperation::PATTERN_COPY);
        true
    });
    if drawn { color & 0xff_ffff } else { u32::MAX }
}

pub(crate) fn get_pixel(dc: u32, x: i32, y: i32) -> u32 {
    let canvas = session().and_then(|session| session.gdi.canvas(session, dc));
    let Some(canvas) = canvas else {
        return u32::MAX;
    };
    let point = canvas.place_point(Point { x, y });
    if !canvas.clip.contains(point) {
        return u32::MAX;
    }
    super::surface::to_color_ref(canvas.surface.lock().read(point.x, point.y))
}

fn region_runs(gdi: &Gdi, canvas: &Canvas, region: u32) -> Option<Region> {
    let mut region = gdi.region(region)?.get();
    region.offset(canvas.origin);
    Some(region)
}

pub(crate) fn fill_region(dc: u32, region: u32, brush: u32) -> bool {
    draw(dc, |session, gdi, canvas| {
        let Some(region) = region_runs(gdi, &canvas, region) else {
            return false;
        };
        let paint = gdi.paint_of(&canvas, brush);
        fill_runs(session, &canvas, region.parts(), &paint);
        true
    })
}

pub(crate) fn invert_region(dc: u32, region: u32) -> bool {
    const INVERT: u32 = 0x0055_0009;
    draw(dc, |session, gdi, canvas| {
        let Some(region) = region_runs(gdi, &canvas, region) else {
            return false;
        };
        for part in region.parts() {
            let operation = RasterOperation::from_code(INVERT);
            canvas.fill(session, *part, &Paint::Solid(0), operation);
        }
        true
    })
}

pub(crate) fn frame_region(dc: u32, region: u32, brush: u32, width: i32, height: i32) -> bool {
    draw(dc, |session, gdi, canvas| {
        let Some(region) = region_runs(gdi, &canvas, region) else {
            return false;
        };
        let mut inner = region.clone();
        for (x, y) in [(width, 0), (-width, 0), (0, height), (0, -height)] {
            let mut moved = region.clone();
            moved.offset(Point { x, y });
            inner.intersect_region(&moved);
        }
        let mut frame = region;
        frame.subtract_region(&inner);
        let paint = gdi.paint_of(&canvas, brush);
        fill_runs(session, &canvas, frame.parts(), &paint);
        true
    })
}

pub(crate) fn window_of(dc: u32) -> u64 {
    let Some(session) = session() else {
        return 0;
    };
    let target = session.gdi.dc(dc).map(|dc| dc.lock().target);
    match target {
        Some(Target::Window { handle, .. }) => handle.into(),
        Some(Target::Screen) => session.root().into(),
        _ => 0,
    }
}
