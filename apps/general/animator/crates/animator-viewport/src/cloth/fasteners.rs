use std::sync::Arc;

use animator_cast::FigureId;
use animator_cloth::Surface;
use animator_stage::{FastenerDraft, Lens, PaintSurface, Stage};
use animator_ui::{disc, stroke};
use animator_wardrobe::{Closed, Travel};
use rikka_app::prelude::*;
use rikka_model::glam::Vec3;
use rikka_physics_tailor::VertexKey;
use rikka_ui::motion;

const MARKER: f32 = 6.0;
const LIT: f32 = 1.35;
const REACH: f32 = 14.0;
const OUTLINE: f32 = 1.5;
const LINE: f32 = 3.0;
const STEPS: usize = 32;
const HINT: Color = Color::rgb(1.0, 0.78, 0.35);
const SHADE: Color = Color::rgb(0.0, 0.0, 0.0);
const SIZE: &str = "animator.fastener.size";
const FILL: &str = "animator.fastener.fill";

#[derive(Clone, Debug, PartialEq)]
pub struct FastenerSpot {
    pub at: f32,
    pub ends: [VertexKey; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct FastenerMark {
    pub name: String,
    pub spots: Vec<FastenerSpot>,
    pub travel: Travel,
    pub opens_both_ways: bool,
    pub closed: Closed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FastenerAim {
    pub figure: FigureId,
    pub marks: Arc<[FastenerMark]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum End {
    From,
    To,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Handle {
    mark: usize,
    end: End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    handle: Handle,
    closed: Closed,
}

#[derive(Debug, Default)]
pub(crate) struct FastenerGizmo {
    lit: Option<Handle>,
    drag: Option<Drag>,
}

pub(crate) enum Press {
    Grabbed,
    Set(String, Closed),
}

struct Rail {
    points: Vec<(f32, Vec3)>,
}

impl Rail {
    fn of(mark: &FastenerMark, surface: &Surface) -> Option<Rail> {
        let mut points: Vec<(f32, Vec3)> = mark
            .spots
            .iter()
            .filter_map(|spot| {
                let [one, other] = spot.ends.map(|end| surface.place(end));
                Some((spot.at, (one? + other?) * 0.5))
            })
            .collect();
        points.sort_by(|one, other| one.0.total_cmp(&other.0));
        (!points.is_empty()).then_some(Rail { points })
    }

    fn at(&self, share: f32) -> Vec3 {
        let next = self.points.partition_point(|(at, _)| *at < share);
        let last = self.points.len() - 1;
        let (above, below) = (
            self.points[next.min(last)],
            self.points[next.saturating_sub(1)],
        );
        let span = above.0 - below.0;
        match span > 0.0 {
            true => below
                .1
                .lerp(above.1, ((share - below.0) / span).clamp(0.0, 1.0)),
            false => above.1,
        }
    }

    fn middle(&self) -> Vec3 {
        self.points.iter().map(|(_, point)| *point).sum::<Vec3>() / self.points.len() as f32
    }

    fn nearest(&self, lens: &Lens, at: Point) -> Option<f32> {
        let shares = (0..=STEPS).map(|step| step as f32 / STEPS as f32);
        let mut best: Option<(f32, f32)> = None;
        let mut before: Option<(f32, Point)> = None;
        for share in shares {
            let Some(here) = lens.project(self.at(share)) else {
                before = None;
                continue;
            };
            let (near, along) = match before {
                Some((last, from)) => {
                    let way = here - from;
                    let length = way.x * way.x + way.y * way.y;
                    let off = at - from;
                    let part = match length > 0.0 {
                        true => ((off.x * way.x + off.y * way.y) / length).clamp(0.0, 1.0),
                        false => 0.0,
                    };
                    (from + way * part, last + (share - last) * part)
                }
                None => (here, share),
            };
            let away = near.distance(at);
            if best.is_none_or(|(nearest, _)| away < nearest) {
                best = Some((away, along));
            }
            before = Some((share, here));
        }
        best.map(|(_, share)| share)
    }
}

fn handles(mark: &FastenerMark, rail: &Rail, closed: Closed) -> Vec<(End, Vec3)> {
    match (mark.travel, mark.opens_both_ways) {
        (Travel::Snaps, _) => vec![(End::To, rail.middle())],
        (Travel::Slides, false) => vec![(End::To, rail.at(closed.to))],
        (Travel::Slides, true) => vec![
            (End::To, rail.at(closed.to)),
            (End::From, rail.at(closed.from)),
        ],
    }
}

impl FastenerGizmo {
    fn closed(&self, index: usize, mark: &FastenerMark) -> Closed {
        match self.drag {
            Some(drag) if drag.handle.mark == index => drag.closed,
            _ => mark.closed,
        }
    }

    fn hit(
        &self,
        aim: &FastenerAim,
        seen: &PaintSurface,
        frame: Rect,
        at: Point,
    ) -> Option<Handle> {
        let lens = Lens::new(seen.view_projection, frame);
        let mut best: Option<(f32, Handle)> = None;
        for (index, mark) in aim.marks.iter().enumerate() {
            let Some(rail) = Rail::of(mark, &seen.surface) else {
                continue;
            };
            for (end, point) in handles(mark, &rail, self.closed(index, mark)) {
                let Some(away) = lens.project(point).map(|point| point.distance(at)) else {
                    continue;
                };
                if away <= REACH && best.is_none_or(|(nearest, _)| away < nearest) {
                    best = Some((away, Handle { mark: index, end }));
                }
            }
        }
        best.map(|(_, handle)| handle)
    }

    pub(crate) fn hover(
        &mut self,
        aim: &FastenerAim,
        seen: Option<&PaintSurface>,
        frame: Rect,
        at: Option<Point>,
    ) -> bool {
        let lit = at
            .zip(seen)
            .and_then(|(at, seen)| self.hit(aim, seen, frame, at));
        std::mem::replace(&mut self.lit, lit) != lit
    }

    pub(crate) fn press(
        &mut self,
        aim: &FastenerAim,
        seen: &PaintSurface,
        frame: Rect,
        at: Point,
    ) -> Option<Press> {
        let handle = self.hit(aim, seen, frame, at)?;
        let mark = &aim.marks[handle.mark];
        match mark.travel {
            Travel::Snaps => Some(Press::Set(mark.name.clone(), mark.closed.toggled())),
            Travel::Slides => {
                self.drag = Some(Drag {
                    handle,
                    closed: mark.closed,
                });
                Some(Press::Grabbed)
            }
        }
    }

    pub(crate) fn travel(&mut self, aim: &FastenerAim, stage: &mut Stage, frame: Rect, at: Point) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let Some(mark) = aim.marks.get(drag.handle.mark) else {
            return;
        };
        let share = stage
            .paint_surface()
            .filter(|seen| seen.figure == aim.figure)
            .and_then(|seen| {
                let lens = Lens::new(seen.view_projection, frame);
                Rail::of(mark, &seen.surface)?.nearest(&lens, at)
            });
        let Some(share) = share else {
            return;
        };
        drag.closed = match drag.handle.end {
            End::To => drag.closed.ending_at(share),
            End::From => drag.closed.beginning_at(share),
        };
        stage.draft_fastener(Some(FastenerDraft {
            figure: aim.figure,
            fastener: mark.name.clone(),
            closed: drag.closed,
        }));
    }

    pub(crate) fn release(
        &mut self,
        aim: &FastenerAim,
        stage: &mut Stage,
    ) -> Option<(String, Closed)> {
        let drag = self.drag.take()?;
        let moved = aim
            .marks
            .get(drag.handle.mark)
            .filter(|mark| mark.closed != drag.closed);
        if moved.is_none() {
            stage.draft_fastener(None);
        }
        Some((moved?.name.clone(), drag.closed))
    }

    pub(crate) fn cancel(&mut self, stage: &mut Stage) -> bool {
        let was_dragging = self.drag.take().is_some();
        if was_dragging {
            stage.draft_fastener(None);
        }
        was_dragging
    }

    pub(crate) fn paint(
        &self,
        ctx: &mut PaintCtx<'_>,
        aim: &FastenerAim,
        seen: &PaintSurface,
        frame: Rect,
    ) {
        let lens = Lens::new(seen.view_projection, frame);
        ctx.clipped(frame, |ctx| {
            for (index, mark) in aim.marks.iter().enumerate() {
                let Some(rail) = Rail::of(mark, &seen.surface) else {
                    continue;
                };
                let closed = self.closed(index, mark);
                if mark.travel == Travel::Slides {
                    track(ctx, &lens, &rail, closed);
                }
                for (end, point) in handles(mark, &rail, closed) {
                    let handle = Handle { mark: index, end };
                    let is_lit = self.lit == Some(handle)
                        || self.drag.is_some_and(|drag| drag.handle == handle);
                    if let Some(at) = lens.project(point) {
                        let is_open = mark.travel == Travel::Snaps && closed.is_open();
                        knob(ctx, (mark.name.as_str(), end), at, is_lit, is_open);
                    }
                }
            }
        });
    }
}

fn track(ctx: &mut PaintCtx<'_>, lens: &Lens, rail: &Rail, closed: Closed) {
    let mut before: Option<(f32, Point)> = None;
    for step in 0..=STEPS {
        let share = step as f32 / STEPS as f32;
        let here = lens.project(rail.at(share)).map(|at| (share, at));
        if let (Some((last, from)), Some((share, to))) = (before, here) {
            let middle = (last + share) * 0.5;
            let is_closed = (closed.from..=closed.to).contains(&middle) && !closed.is_open();
            let hue = match is_closed {
                true => HINT.scale_alpha(0.9),
                false => HINT.scale_alpha(0.25),
            };
            stroke(ctx, from, to, LINE + OUTLINE, SHADE.scale_alpha(0.25));
            stroke(ctx, from, to, LINE, hue);
        }
        before = here;
    }
}

fn knob(ctx: &mut PaintCtx<'_>, key: (&str, End), at: Point, is_lit: bool, is_open: bool) {
    let size = match is_lit {
        true => MARKER * LIT,
        false => MARKER,
    };
    let fill = match is_open {
        true => HINT.scale_alpha(0.12),
        false => HINT,
    };
    let size = ctx.animate_curve((SIZE, key), size, motion::LIFT);
    let fill = ctx.animate_curve((FILL, key), fill, motion::HOVER);
    ctx.draw_quad(disc(at, size + OUTLINE).fill(SHADE.scale_alpha(0.35)));
    ctx.draw_quad(disc(at, size).fill(fill).stroke(OUTLINE, HINT));
}
