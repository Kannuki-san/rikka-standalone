use std::sync::Arc;
use std::time::Instant;

use rikka_app::prelude::*;
use rikka_ui::Action;
use rikka_video_playback::Transport;
use rikka_video_project::{Clip, Project, Source, Stream};

const ROW: f32 = 8.0;
const GAP: f32 = 3.0;
const MOST: f32 = 88.0;
const PADDING: f32 = 6.0;
const FAINT: f32 = 0.55;
const HEAD: f32 = 2.0;
const KNOB: f32 = 10.0;
const NARROWEST: f32 = 2.0;

/// The whole timeline at a glance, to see where one is and to turn to another moment.
pub(crate) struct Strip {
    pub(crate) project: Arc<Project>,
    pub(crate) transport: Transport,
    pub(crate) lit: Arc<[i64]>,
    pub(crate) on_seek: Action<(i64,)>,
}

impl std::fmt::Debug for Strip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Strip").finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Held {
    is_seeking: bool,
}

impl Strip {
    fn rows(project: &Project) -> usize {
        let layers = project.layers();
        let last = layers.iter().rposition(|layer| !layer.clips().is_empty());
        last.map_or(1, |last| last + 1)
    }

    pub(crate) fn height(&self) -> f32 {
        let rows = Strip::rows(&self.project) as f32;
        (rows * (ROW + GAP) - GAP + PADDING * 2.0).min(MOST)
    }

    fn x_of(&self, track: Rect, frame: f64) -> f32 {
        let end = self.project.end().max(1) as f64;
        track.x() + track.width() * (frame / end).clamp(0.0, 1.0) as f32
    }

    fn hue(&self, clip: &Clip) -> Color {
        let palette = palette();
        match clip.source() {
            Source::Graphic(_) => palette.warning,
            Source::Region(_) => theme().hue(Hue::Magenta),
            Source::Camera(_) => palette.text_muted,
            Source::Footage { .. } if self.project.carries(clip, Stream::Picture) => palette.accent,
            Source::Footage { .. } => palette.success,
        }
    }

    fn track(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x() + KNOB / 2.0,
            bounds.y() + PADDING,
            (bounds.width() - KNOB).max(1.0),
            (bounds.height() - PADDING * 2.0).max(1.0),
        )
    }

    fn seek(&self, ctx: &mut EventCtx<'_>, x: f32) {
        let track = Strip::track(ctx.bounds());
        let along = ((x - track.x()) / track.width()).clamp(0.0, 1.0);
        let frame = (f64::from(along) * self.project.end() as f64).round() as i64;
        ctx.act(&self.on_seek, (frame,));
    }
}

impl Widget for Strip {
    type State = Held;

    fn paint(&self, _: &mut Held, ctx: &mut PaintCtx<'_>) {
        if self.transport.is_playing() {
            ctx.request_frame();
        }
        let track = Strip::track(ctx.bounds());
        let rows = Strip::rows(&self.project);
        let pitch = (track.height() + GAP) / rows as f32;
        let row = (pitch - GAP).max(1.0);
        for (index, layer) in self.project.layers().iter().enumerate().take(rows) {
            let y = track.max_y() - (index as f32 + 1.0) * pitch + GAP;
            for clip in layer.clips() {
                let (from, to) = (clip.start(), clip.end());
                let is_lit = self.lit.iter().any(|frame| (from..to).contains(frame));
                let lit = ctx.progress(("lit", clip.id()), is_lit, motion::HOVER, motion::HOVER);
                let left = self.x_of(track, from as f64);
                let right = self.x_of(track, to as f64);
                let color = self.hue(clip).scale_alpha(FAINT + (1.0 - FAINT) * lit);
                let body = Rect::new(left, y, (right - left - 1.0).max(NARROWEST), row);
                ctx.draw_quad(Quad::new(body).fill(color).radius(Corner::Detail));
            }
        }
        let x = self.x_of(track, self.transport.exact(Instant::now()));
        let ink = palette().text;
        let head = Rect::new(x - HEAD / 2.0, track.y(), HEAD, track.height());
        ctx.draw_quad(Quad::new(head).fill(ink).radius(HEAD / 2.0));
        ctx.draw_circle(Point::new(x, track.y()), KNOB * 0.8, ink);
    }

    fn event(&self, held: &mut Held, event: &Event, ctx: &mut EventCtx<'_>) {
        match *event {
            Event::PointerPressed {
                position,
                button: PointerButton::Primary,
                ..
            } => {
                held.is_seeking = true;
                ctx.capture_pointer();
                ctx.set_handled();
                self.seek(ctx, position.x);
            }
            Event::PointerMoved(position) if held.is_seeking => self.seek(ctx, position.x),
            Event::PointerReleased { .. } | Event::PointerCancelled if held.is_seeking => {
                held.is_seeking = false;
                ctx.release_pointer();
            }
            _ => {}
        }
    }
}
