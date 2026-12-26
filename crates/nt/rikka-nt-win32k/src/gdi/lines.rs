use super::shapes;
use super::surface::{Format, Paint, RasterOperation, Surface};
use crate::geometry::{Point, Rect, Region};

impl Surface {
    pub(super) fn draw_line(
        &mut self,
        (from, to): (Point, Point),
        clip: &Region,
        color: u32,
        operation: RasterOperation,
    ) -> Rect {
        let bounds = Rect::new(from.x, from.y, to.x, to.y).normalized();
        let bounds = Rect::new(
            bounds.left,
            bounds.top,
            bounds.right.saturating_add(1),
            bounds.bottom.saturating_add(1),
        );
        let is_seen_whole = matches!(clip.parts(), [part]
            if part.intersection(&self.bounds()).intersection(&bounds) == bounds);
        if is_seen_whole
            && self.format == Format::Rgb32
            && operation == RasterOperation::PATTERN_COPY
        {
            unsafe { self.run_along(from, to, color) };
            return bounds;
        }
        let paint = Paint::Solid(color);
        shapes::line(from, to, |point| {
            let dot = Rect::from_size(point.x, point.y, 1, 1);
            self.fill(&dot, clip, &paint, operation);
        });
        bounds
    }

    unsafe fn run_along(&mut self, from: Point, to: Point, color: u32) {
        let (width, height) = ((to.x - from.x).abs(), (to.y - from.y).abs());
        let right = (to.x - from.x).signum() as isize;
        let down = (self.stride / size_of::<u32>()) as isize;
        let down = if self.is_bottom_up { -down } else { down };
        let down = (to.y - from.y).signum() as isize * down;
        let (long, short, along, across) = if width >= height {
            (width, height, right, down)
        } else {
            (height, width, down, right)
        };
        if long == 0 {
            return;
        }
        let start = unsafe { self.row(from.y).cast::<u32>().offset(from.x as isize) };
        let (long, short) = (long as u64, short as u64);
        let part = u128::from(u64::MAX / (2 * long) + 1);
        let step = u128::from(2 * short) * part;
        let mut gone = u128::from(long - 1) * part;
        let mut at = start;
        for _ in 0..long {
            let shifted = (gone >> u64::BITS) as isize * across;
            unsafe { at.wrapping_offset(shifted).write(color) };
            gone += step;
            at = at.wrapping_offset(along);
        }
    }
}
