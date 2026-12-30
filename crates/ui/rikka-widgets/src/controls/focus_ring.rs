use rikka_types::{Color, Rect};
use rikka_ui::{PaintCtx, Quad, motion};

const REACH: f32 = 4.0;

const THICKNESS: f32 = 2.0;

const MOTION: &str = "focus-ring";

pub(crate) fn paint(ctx: &mut PaintCtx<'_>, around: Rect, radius: f32) {
    let shown = ctx.progress(MOTION, ctx.focus_visible(), motion::HOVER, motion::HOVER);
    if shown <= 0.0 {
        return;
    }
    let accent = ctx.theme().palette().accent;
    ctx.draw_quad(
        Quad::new(around.inflate(REACH))
            .fill(Color::TRANSPARENT)
            .radius(radius + REACH)
            .stroke(THICKNESS, accent.scale_alpha(shown)),
    );
}
