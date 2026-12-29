use ade_picture_tools::Rect as Area;
use rikka_app::prelude::*;
use rikka_types::RoundedRect;
use rikka_ui::{Action, Behavior, DRAG_SLOP, Quad};

use crate::picture::camera::Camera;
use crate::picture::frames::Frames;

const GLOW: f32 = 2.0;
const HALO: f32 = 6.0;
const FAINT: f32 = 0.35;

pub(crate) struct Canvas {
    pub(crate) camera: Camera,
    pub(crate) frames: Frames,
    pub(crate) before: Option<Frames>,
    /// The state before covers the one now.
    pub(crate) compares: bool,
    pub(crate) lit: Option<Area>,
    pub(crate) on_point: Action<(Point,)>,
}

impl std::fmt::Debug for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canvas").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Held {
    last: Option<Point>,
    pressed: Option<Point>,
}

impl Canvas {
    fn draw(&self, ctx: &mut PaintCtx<'_>, frames: &Frames, place: Rect) {
        let texels = place.width() / frames.size.width.max(1.0) * ctx.scale();
        let image = frames.at(texels).clone();
        match texels >= 2.0 {
            true => ctx.draw_image_pixelated(place, image),
            false => ctx.draw_image(place, image),
        }
    }

    fn light(&self, ctx: &mut PaintCtx<'_>, place: Rect, scale: f32) {
        let corner =
            |x: u32, y: u32| Point::new(place.x() + x as f32 * scale, place.y() + y as f32 * scale);
        let target = self.lit.map(|area| {
            let from = corner(area.left, area.top);
            let to = corner(area.left + area.width, area.top + area.height);
            Rect::new(from.x, from.y, to.x - from.x, to.y - from.y)
        });
        let shown = ctx.progress("lit", target.is_some(), motion::HOVER, motion::HOVER);
        let edges = [
            target.map(|rect| rect.x()),
            target.map(|rect| rect.y()),
            target.map(|rect| rect.width()),
            target.map(|rect| rect.height()),
        ];
        let mut held = [0.0; 4];
        for (at, edge) in edges.into_iter().enumerate() {
            match ctx.hold(("lit", at), edge, motion::DRAG) {
                Some(value) => held[at] = value,
                None => return,
            }
        }
        if shown <= 0.0 {
            return;
        }
        let rect = Rect::new(held[0], held[1], held[2], held[3]);
        let accent = palette().accent;
        ctx.with_opacity(shown, |ctx| {
            ctx.draw_quad(
                Quad::new(rect)
                    .stroke(HALO, accent.with_alpha(FAINT))
                    .radius(Corner::Item),
            );
            ctx.draw_quad(Quad::new(rect).stroke(GLOW, accent).radius(Corner::Item));
        });
    }
}

impl Widget for Canvas {
    type State = Held;

    fn paint(&self, _: &mut Held, ctx: &mut PaintCtx<'_>) {
        let bounds = ctx.bounds();
        self.camera.meet(bounds.size);
        let view = self.camera.read();
        let placed = view.placed();
        let place = ctx.snap_rect(Rect::new(
            bounds.x() + placed.x(),
            bounds.y() + placed.y(),
            placed.width(),
            placed.height(),
        ));
        ctx.clipped(RoundedRect::new(bounds, 0.0), |ctx| {
            crate::picture::checker::fill(
                ctx,
                place.intersection(&bounds).unwrap_or(place),
                place.origin,
            );
            self.draw(ctx, &self.frames, place);
            let compared = ctx.progress("before", self.compares, motion::HOVER, motion::HOVER);
            if let Some(before) = self.before.as_ref().filter(|_| compared > 0.0) {
                ctx.with_opacity(compared, |ctx| self.draw(ctx, before, place));
            }
            self.light(ctx, place, view.scale());
        });
    }

    fn event(&self, held: &mut Held, event: &Event, ctx: &mut EventCtx<'_>) {
        let origin = ctx.bounds().origin;
        let inside = |at: Point| Point::new(at.x - origin.x, at.y - origin.y);
        match *event {
            Event::PointerPressed {
                position,
                button: PointerButton::Primary | PointerButton::Middle,
                ..
            } => {
                *held = Held {
                    last: Some(position),
                    pressed: Some(position),
                };
                ctx.capture_pointer();
            }
            Event::PointerMoved(position) => {
                let Some(last) = held.last else {
                    return;
                };
                if let Some(pressed) = held.pressed {
                    if pressed.distance(position) <= DRAG_SLOP {
                        return;
                    }
                    held.pressed = None;
                }
                held.last = Some(position);
                self.camera
                    .pan(Point::new(position.x - last.x, position.y - last.y));
                ctx.request_paint();
            }
            Event::PointerReleased { .. } => {
                if let Some(at) = held.pressed {
                    let place = self.camera.read().to_content(inside(at));
                    let size = self.frames.size;
                    if (0.0..size.width).contains(&place.x) && (0.0..size.height).contains(&place.y)
                    {
                        ctx.act(&self.on_point, (place,));
                    }
                }
                *held = Held::default();
                ctx.release_pointer();
            }
            Event::PointerCancelled => *held = Held::default(),
            Event::Scroll {
                delta, position, ..
            } => {
                self.camera.magnify(delta.zoom(), inside(position));
                ctx.request_paint();
            }
            _ => {}
        }
    }

    fn behavior(&self, _: &Held) -> Behavior {
        Behavior::FOCUSABLE
    }
}
