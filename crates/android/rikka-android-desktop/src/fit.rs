use rikka_types::{Point, Rect, Size, TextTarget};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    scale: f64,
    left: f64,
    top: f64,
}

impl Fit {
    pub(crate) fn whole(scale: f64) -> Self {
        Self {
            scale,
            left: 0.0,
            top: 0.0,
        }
    }

    pub(crate) fn within(pixels: (i32, i32), size: (i32, i32)) -> Self {
        let across = f64::from(pixels.0.max(1)) / f64::from(size.0.max(1));
        let down = f64::from(pixels.1.max(1)) / f64::from(size.1.max(1));
        let scale = across.max(down);
        let gap = |len: i32, pixels: i32| (f64::from(len) - f64::from(pixels) / scale) / 2.0;
        Self {
            scale,
            left: gap(size.0, pixels.0),
            top: gap(size.1, pixels.1),
        }
    }

    pub(crate) fn to_pixels(self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.left) * self.scale, (y - self.top) * self.scale)
    }

    pub(crate) fn place(self, [left, top, width, height]: [i32; 4]) -> [i32; 4] {
        let across = |pixels: i32| (f64::from(pixels) / self.scale + self.left).round() as i32;
        let down = |pixels: i32| (f64::from(pixels) / self.scale + self.top).round() as i32;
        let (from_left, from_top) = (across(left), down(top));
        [
            from_left,
            from_top,
            (across(left + width) - from_left).max(1),
            (down(top + height) - from_top).max(1),
        ]
    }

    pub(crate) fn place_text(self, target: TextTarget) -> TextTarget {
        let len = |pixels: f32| pixels / self.scale as f32;
        let Rect { origin, size } = target.caret;
        TextTarget {
            caret: Rect {
                origin: Point::new(
                    len(origin.x) + self.left as f32,
                    len(origin.y) + self.top as f32,
                ),
                size: Size::new(len(size.width), len(size.height)),
            },
            ..target
        }
    }
}
