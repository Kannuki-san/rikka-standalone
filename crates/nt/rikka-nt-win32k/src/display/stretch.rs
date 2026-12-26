use rikka_nt_shared::Private;

use crate::geometry::{Point, Rect};
use crate::metrics::Screen;
use crate::session::Session;

use super::toplevel::Asked;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stretch(f64);

impl Stretch {
    pub(super) const NONE: Self = Self(1.0);

    pub(super) fn usual() -> Self {
        let _shared = Private::leave();
        Session::current().map_or(Self::NONE, |session| Self(session.display.grain()))
    }

    pub(super) fn new(asked: &Asked, width: i32, height: i32) -> Self {
        let is_sized = asked.width > 0 && asked.height > 0 && width > 0 && height > 0;
        if !asked.is_fullscreen || !is_sized {
            return Self::usual();
        }
        let share = |asked: i32, side: i32| f64::from(asked) / f64::from(side);
        Self(share(asked.width, width).min(share(asked.height, height)))
    }

    pub(super) fn side(self, side: i32) -> i32 {
        (f64::from(side) * self.0).round() as i32
    }

    pub(super) fn pixels(self, side: i32) -> i32 {
        (f64::from(side) / self.0).round() as i32
    }

    pub(super) fn point(self, point: Point) -> Point {
        Point {
            x: self.side(point.x),
            y: self.side(point.y),
        }
    }

    pub(super) fn rect(self, rect: Rect) -> Rect {
        Rect {
            left: self.side(rect.left),
            top: self.side(rect.top),
            right: self.side(rect.right),
            bottom: self.side(rect.bottom),
        }
    }

    pub(super) fn pixel(self, x: f64, y: f64) -> Point {
        let side = |side: f64| (side / self.0).floor() as i32;
        Point {
            x: side(x),
            y: side(y),
        }
    }

    pub(super) fn way(self, (x, y): (f64, f64)) -> (f64, f64) {
        (x / self.0, y / self.0)
    }
}

pub(super) fn size_asked(asked: &Asked, screen: Screen) -> (i32, i32) {
    if asked.is_fullscreen {
        (screen.width, screen.height)
    } else {
        let usual = Stretch::usual();
        (usual.pixels(asked.width), usual.pixels(asked.height))
    }
}
