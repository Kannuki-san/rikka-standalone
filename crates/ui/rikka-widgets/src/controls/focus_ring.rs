use rikka_types::{Color, CornerRadii, Rect};
use rikka_ui::{PaintCtx, Quad, motion};

const REACH: f32 = 4.0;

const THICKNESS: f32 = 2.0;

const MOTION: &str = "focus-ring";

pub(crate) fn paint_around(ctx: &mut PaintCtx<'_>, control: Rect, radius: f32) {
    paint(ctx, control.inflate(REACH), radius + REACH);
}

pub(crate) fn paint_within(ctx: &mut PaintCtx<'_>, surface: Rect, radius: CornerRadii) {
    paint(ctx, surface, radius);
}

fn paint(ctx: &mut PaintCtx<'_>, ring: Rect, radius: impl Into<CornerRadii>) {
    let shown = ctx.progress(MOTION, ctx.focus_visible(), motion::HOVER, motion::HOVER);
    if shown <= 0.0 {
        return;
    }
    let accent = ctx.theme().palette().accent;
    ctx.draw_quad(
        Quad::new(ring)
            .fill(Color::TRANSPARENT)
            .radius(radius)
            .stroke(THICKNESS, accent.scale_alpha(shown)),
    );
}
