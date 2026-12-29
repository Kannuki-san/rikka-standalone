use std::sync::{Arc, OnceLock};

use rikka_app::prelude::*;
use rikka_types::RoundedRect;
use rikka_ui::ImageSource;

const SQUARE: f32 = 8.0;
const SQUARES: u32 = 32;
const LIGHT: [u8; 4] = [255, 255, 255, 255];
const DARK: [u8; 4] = [204, 204, 204, 255];

fn pattern() -> ImageSource {
    static PATTERN: OnceLock<Arc<[u8]>> = OnceLock::new();
    let pixels = PATTERN.get_or_init(|| {
        (0..SQUARES * SQUARES)
            .flat_map(|at| match (at % SQUARES + at / SQUARES) % 2 {
                0 => LIGHT,
                _ => DARK,
            })
            .collect()
    });
    ImageSource::Rgba {
        width: SQUARES,
        height: SQUARES,
        pixels: Arc::clone(pixels),
    }
}

/// Shows where a picture is clear.
pub(crate) fn fill(ctx: &mut PaintCtx<'_>, area: Rect, anchor: Point) {
    let tile = SQUARE * SQUARES as f32;
    let first = |edge: f32, anchor: f32| anchor + ((edge - anchor) / tile).floor() * tile;
    ctx.clipped(RoundedRect::new(area, 0.0), |ctx| {
        let mut y = first(area.min_y(), anchor.y);
        while y < area.max_y() {
            let mut x = first(area.min_x(), anchor.x);
            while x < area.max_x() {
                ctx.draw_image_pixelated(Rect::new(x, y, tile, tile), pattern());
                x += tile;
            }
            y += tile;
        }
    });
}
