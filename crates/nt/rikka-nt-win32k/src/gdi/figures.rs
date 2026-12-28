use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::User;
use rikka_types::Point as Spot;
use rikka_vector::{Cap, Join, Path, Stroke, Stroker, Transform, Verb};

use super::dc::{Attributes, Canvas, Trace, rounded};
use super::draw::draw;
use super::region::Complexity;
use super::regions::combined;
use super::shapes::{self, ALL_ROWS, Contour, Ellipse, FillRule, Turn};
use super::surface::{Paint, RasterOperation};
use super::table::{Gdi, Pen};
use super::{clipping, session};
use crate::geometry::{Point, Rect, Region};
use crate::session::Session;

const TOLERANCE: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Parts {
    Inside,
    Outline,
    Both,
}

pub(super) fn fill_runs(session: &Session, canvas: &Canvas, runs: &[Rect], paint: &Paint) {
    if *paint == Paint::None {
        return;
    }
    let operation = canvas.attributes.operation();
    let mut surface = canvas.surface.lock();
    let mut touched = Rect::default();
    for run in runs {
        surface.fill(run, &canvas.clip, paint, operation);
        touched = touched.union(run);
    }
    drop(surface);
    canvas.touched(session, touched);
}

fn seen_rows(canvas: &Canvas) -> (i32, i32) {
    let bounds = canvas.clip.bounds();
    (bounds.top, bounds.bottom)
}

fn fill(session: &Session, gdi: &Gdi, canvas: &Canvas, contours: &[Contour]) {
    let paint = gdi.selected_brush(canvas);
    if paint == Paint::None {
        return;
    }
    let rule = FillRule::from_mode(canvas.attributes.fill_mode.into());
    let runs = shapes::runs(contours, rule, seen_rows(canvas));
    fill_runs(session, canvas, &runs, &paint);
}

fn stroke_thin(session: &Session, canvas: &Canvas, contours: &[Contour], pen: &Pen, paint: &Paint) {
    let operation = canvas.attributes.operation();
    let dashes = pen.dashes();
    let whole: f32 = dashes.iter().sum();
    let fills_gaps = canvas.attributes.is_opaque && pen.extended.is_none();
    let gap = fills_gaps.then_some(Paint::Solid(canvas.attributes.background));
    let mut surface = canvas.surface.lock();
    let mut touched = Rect::default();
    for contour in contours {
        let mut points: Vec<Point> = contour.points.iter().map(|spot| rounded(*spot)).collect();
        if contour.is_closed {
            points.extend(points.first().copied());
        }
        if let Paint::Solid(color) = paint
            && whole <= 0.0
        {
            for pair in points.windows(2) {
                let ends = (pair[0], pair[1]);
                let drawn = surface.draw_line(ends, &canvas.clip, *color, operation);
                touched = touched.union(&drawn);
            }
            continue;
        }
        let mut gone = 0.0;
        for pair in points.windows(2) {
            shapes::line(pair[0], pair[1], |point| {
                let is_dash = whole <= 0.0 || {
                    let mut rest = gone % whole;
                    let index = dashes.iter().position(|len| {
                        rest -= len;
                        rest < 0.0
                    });
                    index.is_none_or(|index| index % 2 == 0)
                };
                gone += 1.0;
                let paint = if is_dash { Some(paint) } else { gap.as_ref() };
                if let Some(paint) = paint {
                    let dot = Rect::from_size(point.x, point.y, 1, 1);
                    surface.fill(&dot, &canvas.clip, paint, operation);
                    touched = touched.union(&dot);
                }
            });
        }
    }
    drop(surface);
    canvas.touched(session, touched);
}

fn widened(path: &Path, pen: &Pen, width: f32, miter_limit: f32) -> Path {
    const CAPS: u32 = 0x0f00;
    const SQUARE_CAP: u32 = 0x0100;
    const FLAT_CAP: u32 = 0x0200;
    const JOINS: u32 = 0xf000;
    const BEVEL_JOIN: u32 = 0x1000;
    const MITER_JOIN: u32 = 0x2000;
    let (cap, join) = if pen.is_geometric() {
        let cap = match pen.style & CAPS {
            SQUARE_CAP => Cap::Square,
            FLAT_CAP => Cap::Butt,
            _ => Cap::Round,
        };
        let join = match pen.style & JOINS {
            BEVEL_JOIN => Join::Bevel,
            MITER_JOIN => Join::Miter,
            _ => Join::Round,
        };
        (cap, join)
    } else {
        (Cap::Round, Join::Round)
    };
    let dashes: Vec<f32> = if pen.is_geometric() {
        pen.dashes().iter().map(|len| len * width).collect()
    } else {
        Vec::new()
    };
    let stroke = Stroke::new(width)
        .cap(cap)
        .join(join)
        .miter_limit(miter_limit)
        .dashed(&dashes, 0.0);
    let mut outline = Path::new();
    Stroker::new().outline(path, &stroke, TOLERANCE, &mut outline);
    outline
}

fn stroke(session: &Session, gdi: &Gdi, canvas: &Canvas, path: &Path, contours: &[Contour]) {
    const THIN: f32 = 1.5;
    const HALF: f32 = 0.5;
    const INSIDE_FRAME: u32 = 6;
    let Some((pen, color)) = gdi.selected_pen(canvas) else {
        return;
    };
    let paint = match &pen.extended {
        Some(extended) if pen.is_geometric() => gdi.paint_with(canvas, &extended.brush),
        _ => Paint::Solid(color),
    };
    let width = canvas.attributes.length(pen.width as f32);
    if width < THIN || !pen.is_geometric() && !matches!(pen.kind(), 0 | INSIDE_FRAME) {
        stroke_thin(session, canvas, contours, &pen, &paint);
        return;
    }
    let centered = path.transformed(&Transform::translate(HALF, HALF));
    let outline = widened(&centered, &pen, width.round(), canvas.miter_limit);
    let runs = shapes::runs(
        &shapes::contours(&outline),
        FillRule::Winding,
        seen_rows(canvas),
    );
    fill_runs(session, canvas, &runs, &paint);
}

pub(super) fn paint(session: &Session, gdi: &Gdi, canvas: &Canvas, path: &Path, parts: Parts) {
    let origin = canvas.origin;
    let placed = path.transformed(&Transform::translate(origin.x as f32, origin.y as f32));
    let contours = shapes::contours(&placed);
    if parts != Parts::Outline {
        fill(session, gdi, canvas, &contours);
    }
    if parts != Parts::Inside {
        stroke(session, gdi, canvas, &placed, &contours);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Begin {
    Anew,
    AtPosition,
}

fn show(dc: u32, parts: Parts, begin: Begin, figure: impl FnOnce(&Attributes) -> Path) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let gdi = &session.gdi;
    let Some(whole) = gdi.dc(dc) else {
        return false;
    };
    let Ok(drawing) = whole.lock().drawing() else {
        return false;
    };
    let path = figure(&drawing).transformed(&drawing.device());
    if let Trace::Open(open) = &mut whole.lock().settings.path {
        shapes::append(open, &path, begin == Begin::AtPosition);
        return true;
    }
    if let Some(canvas) = gdi.canvas(session, dc) {
        paint(session, gdi, &canvas, &path, parts);
    }
    true
}

pub(super) fn is_tracing(dc: u32) -> bool {
    let dc = session().and_then(|session| session.gdi.dc(dc));
    dc.is_some_and(|dc| matches!(dc.lock().settings.path, Trace::Open(_)))
}

pub(super) fn trace(dc: u32, path: &Path) {
    let dc = session().and_then(|session| session.gdi.dc(dc));
    if let Some(dc) = dc
        && let Trace::Open(open) = &mut dc.lock().settings.path
    {
        shapes::append(open, path, false);
    }
}

fn position_of(dc: u32) -> Option<Attributes> {
    session()?.gdi.attributes(dc)
}

fn line_directly(dc: u32, to: Point) -> Option<bool> {
    const SOLID: u32 = 0;
    const ONE_TO_ONE: (f32, f32) = (1.0, 1.0);
    let session = session()?;
    let gdi = &session.gdi;
    if matches!(gdi.dc(dc)?.lock().settings.path, Trace::Open(_)) {
        return None;
    }
    let canvas = gdi.canvas(session, dc)?;
    let attributes = &canvas.attributes;
    if !attributes.world().is_identity() || attributes.scale() != ONE_TO_ONE {
        return None;
    }
    let (pen, color) = gdi.selected_pen(&canvas)?;
    if pen.extended.is_some() || pen.kind() != SOLID || pen.width > 1 {
        return None;
    }
    let ends = (
        canvas.place_point(attributes.position),
        canvas.place_point(to),
    );
    let touched =
        canvas
            .surface
            .lock()
            .draw_line(ends, &canvas.clip, color, attributes.operation());
    canvas.touched(session, touched);
    Some(attributes.set_position(to).is_ok())
}

pub(crate) fn line_to(dc: u32, x: i32, y: i32) -> bool {
    let to = Point { x, y };
    if let Some(is_shown) = line_directly(dc, to) {
        return is_shown;
    }
    let is_shown = show(dc, Parts::Outline, Begin::AtPosition, |drawing| {
        shapes::polyline(&[drawing.position, to], false)
    });
    is_shown && position_of(dc).is_some_and(|drawing| drawing.set_position(to).is_ok())
}

pub(crate) fn move_to(dc: u32, x: i32, y: i32, before: User<Point>) -> bool {
    let Some(drawing) = position_of(dc) else {
        return false;
    };
    if let Some(before) = before.given()
        && before.write(drawing.position).is_err()
    {
        return false;
    }
    let to = Point { x, y };
    drawing.set_position(to).is_ok()
}

pub(crate) fn rectangle(dc: u32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    let is_upright = position_of(dc).is_some_and(|drawing| !drawing.is_turned());
    if !is_upright || is_tracing(dc) {
        return show(dc, Parts::Both, Begin::Anew, |_| {
            let rect = Rect::new(left, top, right - 1, bottom - 1);
            shapes::polyline(&super::dc::corners(rect), true)
        });
    }
    draw(dc, |session, gdi, canvas| {
        let area = canvas.place(Rect::new(left, top, right, bottom));
        if area.is_empty() {
            return true;
        }
        let paint = gdi.selected_brush(&canvas);
        if paint != Paint::None {
            canvas.fill(session, area, &paint, canvas.attributes.operation());
        }
        let edge = Rect::new(area.left, area.top, area.right - 1, area.bottom - 1);
        let path = shapes::polyline(&super::dc::corners(edge), true);
        let contours = shapes::contours(&path);
        stroke(session, gdi, &canvas, &path, &contours);
        true
    })
}

fn ellipse_in(rect: Rect) -> Ellipse {
    let rect = rect.normalized();
    Ellipse::within(
        rect.left.into(),
        rect.top.into(),
        (rect.right - 1).into(),
        (rect.bottom - 1).into(),
    )
}

pub(crate) fn ellipse(dc: u32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    show(dc, Parts::Both, Begin::Anew, |_| {
        ellipse_in(Rect::new(left, top, right, bottom)).outline()
    })
}

pub(crate) fn round_rect(
    dc: u32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    width: i32,
    height: i32,
) -> bool {
    show(dc, Parts::Both, Begin::Anew, |_| {
        let rect = Rect::new(left, top, right, bottom).normalized();
        let edge = Rect::new(rect.left, rect.top, rect.right - 1, rect.bottom - 1);
        shapes::round_rect(edge, width, height)
    })
}

fn turn_of(dc: u32) -> Turn {
    let dc = session().and_then(|session| session.gdi.dc(dc));
    dc.map_or_else(Turn::default, |dc| dc.lock().settings.turn)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn arc(
    kind: u32,
    dc: u32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
) -> bool {
    const ARC: u32 = 0;
    const ARC_TO: u32 = 1;
    const PIE: u32 = 3;
    let ellipse = ellipse_in(Rect::new(left, top, right, bottom));
    let start = ellipse.angle_of(start_x.into(), start_y.into());
    let end = ellipse.angle_of(end_x.into(), end_y.into());
    let sweep = shapes::sweep(start, end, turn_of(dc));
    let (parts, begin) = match kind {
        ARC => (Parts::Outline, Begin::Anew),
        ARC_TO => (Parts::Outline, Begin::AtPosition),
        _ => (Parts::Both, Begin::Anew),
    };
    let is_shown = show(dc, parts, begin, |drawing| {
        let mut path = Path::new();
        if kind == ARC_TO {
            path.move_to(shapes::spot(drawing.position));
            path.line_to(ellipse.at(start));
        } else {
            path.move_to(ellipse.at(start));
        }
        ellipse.follow(&mut path, start, sweep);
        if kind == PIE {
            path.line_to(ellipse.middle());
        }
        if !matches!(kind, ARC | ARC_TO) {
            path.close();
        }
        path
    });
    if kind != ARC_TO {
        return is_shown;
    }
    let last = rounded(ellipse.at(end));
    is_shown && position_of(dc).is_some_and(|drawing| drawing.set_position(last).is_ok())
}

pub(crate) fn angle_arc(dc: u32, x: i32, y: i32, radius: u32, start: u32, sweep: u32) -> bool {
    let radians = |bits: u32| f64::from(f32::from_bits(bits)).to_radians();
    let (start, sweep) = (radians(start), radians(sweep));
    let circle = Ellipse::around(x.into(), y.into(), radius.into());
    let is_shown = show(dc, Parts::Outline, Begin::AtPosition, |drawing| {
        let mut path = Path::new();
        path.move_to(shapes::spot(drawing.position));
        path.line_to(circle.at(start));
        circle.follow(&mut path, start, sweep);
        path
    });
    let last = rounded(circle.at(start + sweep));
    is_shown && position_of(dc).is_some_and(|drawing| drawing.set_position(last).is_ok())
}

const POLY_POLYGON: u32 = 1;
const POLY_POLYLINE: u32 = 2;
const POLY_BEZIER: u32 = 3;
const POLY_LINE_TO: u32 = 4;
const POLY_BEZIER_TO: u32 = 5;
const POLY_REGION: u32 = 6;

fn read_polygons(points: User<Point>, counts: User<u32>, count: u32) -> Option<Vec<Vec<Point>>> {
    let mut at = 0;
    (0..count as usize)
        .map(|index| {
            let len = counts.at(index).read().ok()? as usize;
            let polygon = points.at(at).read_all(len).ok()?;
            at += len;
            Some(polygon)
        })
        .collect()
}

fn joined(paths: impl Iterator<Item = Path>) -> Path {
    let mut all = Path::new();
    for path in paths {
        shapes::append(&mut all, &path, false);
    }
    all
}

pub(crate) fn poly_poly_draw(
    dc: u32,
    points: User<Point>,
    counts: User<u32>,
    count: u32,
    kind: u32,
) -> u64 {
    let Some(polygons) = read_polygons(points, counts, count) else {
        return 0;
    };
    let closed = || {
        joined(
            polygons
                .iter()
                .map(|polygon| shapes::polyline(polygon, true)),
        )
    };
    let is_shown = match kind {
        POLY_REGION => {
            let contours = shapes::contours(&closed());
            let region = region_of(&contours, FillRule::from_mode(dc));
            return session().map_or(0, |session| session.gdi.new_region(region).into());
        }
        POLY_POLYGON => show(dc, Parts::Both, Begin::Anew, |_| closed()),
        POLY_POLYLINE => show(dc, Parts::Outline, Begin::Anew, |_| {
            joined(polygons.iter().map(|line| shapes::polyline(line, false)))
        }),
        POLY_BEZIER => show(dc, Parts::Outline, Begin::Anew, |_| {
            joined(polygons.iter().map(|curve| shapes::curves(curve)))
        }),
        POLY_LINE_TO | POLY_BEZIER_TO => {
            let is_shown = show(dc, Parts::Outline, Begin::AtPosition, |drawing| {
                let mut points = vec![drawing.position];
                points.extend(polygons.iter().flatten().copied());
                if kind == POLY_BEZIER_TO {
                    shapes::curves(&points)
                } else {
                    shapes::polyline(&points, false)
                }
            });
            let last = polygons.last().and_then(|points| points.last().copied());
            is_shown
                && last.is_none_or(|last| {
                    position_of(dc).is_some_and(|drawing| drawing.set_position(last).is_ok())
                })
        }
        kind => {
            tracing::debug!(kind, "unknown shape");
            false
        }
    };
    is_shown.into()
}

const TYPE_CLOSES: u8 = 1;
const TYPE_LINE: u8 = 2;
const TYPE_CURVE: u8 = 4;
const TYPE_MOVE: u8 = 6;

pub(crate) fn poly_draw(dc: u32, points: User<Point>, kinds: User<u8>, count: u32) -> bool {
    let count = count as usize;
    let (Ok(points), Ok(kinds)) = (points.read_all(count), kinds.read_all(count)) else {
        return false;
    };
    let is_shown = show(dc, Parts::Outline, Begin::AtPosition, |drawing| {
        let mut path = Path::new();
        path.move_to(shapes::spot(drawing.position));
        let mut curve: Vec<Spot> = Vec::new();
        for (point, kind) in points.iter().zip(&kinds) {
            let at = shapes::spot(*point);
            match kind & !TYPE_CLOSES {
                TYPE_MOVE => path.move_to(at),
                TYPE_LINE => path.line_to(at),
                TYPE_CURVE => {
                    curve.push(at);
                    if let [first, second, last] = curve[..] {
                        path.cubic_to(first, second, last);
                        curve.clear();
                    }
                }
                _ => {}
            }
            if kind & TYPE_CLOSES != 0 {
                path.close();
            }
        }
        path
    });
    let last = points.last().copied();
    is_shown
        && last.is_none_or(|last| {
            position_of(dc).is_some_and(|drawing| drawing.set_position(last).is_ok())
        })
}

fn region_of(contours: &[Contour], rule: FillRule) -> Region {
    Region::from_runs(shapes::runs(contours, rule, ALL_ROWS))
}

pub(super) fn enclosed(path: &Path) -> Region {
    region_of(&shapes::contours(path), FillRule::Winding)
}

fn with_trace(dc: u32, change: impl FnOnce(&mut Trace) -> bool) -> bool {
    let dc = session().and_then(|session| session.gdi.dc(dc));
    dc.is_some_and(|dc| change(&mut dc.lock().settings.path))
}

pub(crate) fn begin_path(dc: u32) -> bool {
    with_trace(dc, |trace| {
        *trace = Trace::Open(Path::new());
        true
    })
}

pub(crate) fn end_path(dc: u32) -> bool {
    with_trace(dc, |trace| match std::mem::take(trace) {
        Trace::Open(path) => {
            *trace = Trace::Closed(path);
            true
        }
        other => {
            *trace = other;
            false
        }
    })
}

pub(crate) fn abort_path(dc: u32) -> bool {
    with_trace(dc, |trace| {
        *trace = Trace::None;
        true
    })
}

pub(crate) fn close_figure(dc: u32) -> bool {
    with_trace(dc, |trace| match trace {
        Trace::Open(path) => {
            path.close();
            true
        }
        _ => false,
    })
}

fn take_path(dc: u32) -> Option<Path> {
    let dc = session()?.gdi.dc(dc)?;
    let mut dc = dc.lock();
    match std::mem::take(&mut dc.settings.path) {
        Trace::Closed(path) => Some(path),
        other => {
            dc.settings.path = other;
            None
        }
    }
}

fn paint_path(dc: u32, parts: Parts) -> bool {
    let Some(path) = take_path(dc) else {
        return false;
    };
    draw(dc, |session, gdi, canvas| {
        paint(session, gdi, &canvas, &path, parts);
        true
    })
}

pub(crate) fn fill_path(dc: u32) -> bool {
    paint_path(dc, Parts::Inside)
}

pub(crate) fn stroke_path(dc: u32) -> bool {
    paint_path(dc, Parts::Outline)
}

pub(crate) fn stroke_and_fill_path(dc: u32) -> bool {
    paint_path(dc, Parts::Both)
}

fn replace_path(dc: u32, change: impl FnOnce(&Path) -> Path) -> bool {
    with_trace(dc, |trace| match trace {
        Trace::Closed(path) => {
            *path = change(path);
            true
        }
        _ => false,
    })
}

pub(crate) fn flatten_path(dc: u32) -> bool {
    replace_path(dc, |path| {
        let mut flat = Path::new();
        for contour in shapes::contours(path) {
            let mut points = contour.points.into_iter();
            if let Some(first) = points.next() {
                flat.move_to(first);
            }
            for point in points {
                flat.line_to(point);
            }
            if contour.is_closed {
                flat.close();
            }
        }
        flat
    })
}

pub(crate) fn widen_path(dc: u32) -> bool {
    let Some(session) = session() else {
        return false;
    };
    let Some(canvas) = session.gdi.canvas(session, dc) else {
        return false;
    };
    let Some((pen, _)) = session.gdi.selected_pen(&canvas) else {
        return false;
    };
    let width = canvas.attributes.length(pen.width as f32).max(1.0);
    replace_path(dc, |path| widened(path, &pen, width, canvas.miter_limit))
}

fn fill_rule(dc: u32) -> FillRule {
    position_of(dc).map_or(FillRule::Alternate, |drawing| {
        FillRule::from_mode(drawing.fill_mode.into())
    })
}

pub(crate) fn path_to_region(dc: u32) -> u32 {
    let rule = fill_rule(dc);
    let (Some(session), Some(path)) = (session(), take_path(dc)) else {
        return 0;
    };
    session
        .gdi
        .new_region(region_of(&shapes::contours(&path), rule))
}

pub(crate) fn select_clip_path(dc: u32, mode: u32) -> bool {
    const COPY: u32 = 5;
    let rule = fill_rule(dc);
    let Some(path) = take_path(dc) else {
        return false;
    };
    let region = region_of(&shapes::contours(&path), rule);
    let answer = clipping::change_clip(dc, |present| {
        if mode == COPY {
            Some(region)
        } else {
            combined(present, &region, mode)
        }
    });
    answer != Complexity::Error as i32
}

pub(crate) fn path_points(dc: u32, points: User<Point>, kinds: User<u8>, count: i32) -> i32 {
    const FAILED: i32 = -1;
    let Some(session) = session() else {
        return FAILED;
    };
    let found = session.gdi.dc(dc).and_then(|dc| {
        let dc = dc.lock();
        match &dc.settings.path {
            Trace::Closed(path) => Some((path.clone(), dc.drawing().ok()?)),
            _ => None,
        }
    });
    let Some((path, drawing)) = found else {
        return FAILED;
    };
    let back = drawing.device().inverse().unwrap_or(Transform::IDENTITY);
    let mut spots = path.points().iter().map(|spot| rounded(back.apply(*spot)));
    let mut told: Vec<(Point, u8)> = Vec::new();
    let mut take = |kind: u8, count: usize, told: &mut Vec<(Point, u8)>| {
        told.extend(spots.by_ref().take(count).map(|point| (point, kind)));
    };
    for verb in path.verbs() {
        match verb {
            Verb::Move => take(TYPE_MOVE, 1, &mut told),
            Verb::Line => take(TYPE_LINE, 1, &mut told),
            Verb::Quad => take(TYPE_CURVE, 2, &mut told),
            Verb::Cubic => take(TYPE_CURVE, 3, &mut told),
            Verb::Close => {
                if let Some((_, kind)) = told.last_mut() {
                    *kind |= TYPE_CLOSES;
                }
            }
        }
    }
    if count == 0 {
        return told.len() as i32;
    }
    if (count as usize) < told.len() {
        return FAILED;
    }
    let (at, how): (Vec<Point>, Vec<u8>) = told.into_iter().unzip();
    if points.write_all(&at).is_ok() && kinds.write_all(&how).is_ok() {
        at.len() as i32
    } else {
        FAILED
    }
}

pub(crate) fn flood_fill(dc: u32, x: i32, y: i32, color: u32, kind: u32) -> bool {
    const FILLS_SURFACE: u32 = 1;
    const COLOR_MASK: u32 = 0xff_ffff;
    let mut is_filled = false;
    draw(dc, |session, gdi, canvas| {
        let start = canvas.place_point(Point { x, y });
        let color = super::surface::from_color_ref(color) & COLOR_MASK;
        let bounds = canvas.clip.bounds();
        let paint = gdi.selected_brush(&canvas);
        let mut runs = Vec::new();
        {
            let surface = canvas.surface.lock();
            let bounds = bounds.intersection(&surface.bounds());
            let is_inside = |at: Point| {
                bounds.contains(at) && {
                    let pixel = surface.read(at.x, at.y) & COLOR_MASK;
                    (pixel == color) == (kind == FILLS_SURFACE)
                }
            };
            if !is_inside(start) {
                return false;
            }
            let width = bounds.width() as usize;
            let index =
                |at: Point| (at.y - bounds.top) as usize * width + (at.x - bounds.left) as usize;
            let mut seen = vec![false; width * bounds.height() as usize];
            let mut waiting = vec![start];
            while let Some(at) = waiting.pop() {
                if seen[index(at)] {
                    continue;
                }
                let (mut left, mut right) = (at.x, at.x + 1);
                while is_inside(Point {
                    x: left - 1,
                    y: at.y,
                }) {
                    left -= 1;
                }
                while is_inside(Point { x: right, y: at.y }) {
                    right += 1;
                }
                for x in left..right {
                    seen[index(Point { x, y: at.y })] = true;
                    for y in [at.y - 1, at.y + 1] {
                        let next = Point { x, y };
                        if is_inside(next) && !seen[index(next)] {
                            waiting.push(next);
                        }
                    }
                }
                runs.push(Rect::new(left, at.y, right, at.y + 1));
            }
        }
        is_filled = true;
        fill_runs(session, &canvas, &runs, &paint);
        true
    }) && is_filled
}

pub(super) fn fill_turned(
    session: &Session,
    canvas: &Canvas,
    rect: Rect,
    paint: &Paint,
    operation: RasterOperation,
) {
    let corners = super::dc::corners(rect);
    let path = shapes::polyline(&corners, true).transformed(&canvas.attributes.device());
    let origin = canvas.origin;
    let placed = path.transformed(&Transform::translate(origin.x as f32, origin.y as f32));
    let contours = shapes::contours(&placed);
    for run in shapes::runs(&contours, FillRule::Winding, seen_rows(canvas)) {
        canvas.fill(session, run, paint, operation);
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
pub(crate) struct Numbers([f32; 6]);

unsafe impl Plain for Numbers {}

impl From<Transform> for Numbers {
    fn from(way: Transform) -> Self {
        Self([way.xx, way.yx, way.xy, way.yy, way.dx, way.dy])
    }
}

impl From<Numbers> for Transform {
    fn from(Numbers([xx, yx, xy, yy, dx, dy]): Numbers) -> Self {
        Self::new(xx, yx, xy, yy, dx, dy)
    }
}
