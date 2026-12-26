use std::ops::Range;

use rikka_nt_abi::Plain;
use smallvec::{SmallVec, smallvec};

/// `POINT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Rect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

unsafe impl Plain for Point {}
unsafe impl Plain for Rect {}

impl Rect {
    pub(crate) fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub(crate) fn from_size(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self::new(
            left,
            top,
            left.saturating_add(width),
            top.saturating_add(height),
        )
    }

    pub(crate) fn width(&self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub(crate) fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub(crate) fn origin(&self) -> Point {
        Point {
            x: self.left,
            y: self.top,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub(crate) fn offset(&self, by: Point) -> Self {
        Self::new(
            self.left.saturating_add(by.x),
            self.top.saturating_add(by.y),
            self.right.saturating_add(by.x),
            self.bottom.saturating_add(by.y),
        )
    }

    pub(crate) fn inset(&self, by: Rect) -> Self {
        Self::new(
            self.left + by.left,
            self.top + by.top,
            self.right - by.right,
            self.bottom - by.bottom,
        )
    }

    pub(crate) fn contains(&self, point: Point) -> bool {
        (self.left..self.right).contains(&point.x) && (self.top..self.bottom).contains(&point.y)
    }

    pub(crate) fn intersection(&self, other: &Self) -> Self {
        let common = Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        if common.is_empty() {
            Self::default()
        } else {
            common
        }
    }

    pub(crate) fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    pub(crate) fn normalized(&self) -> Self {
        Self::new(
            self.left.min(self.right),
            self.top.min(self.bottom),
            self.left.max(self.right),
            self.top.max(self.bottom),
        )
    }
}

impl Point {
    pub(crate) fn negated(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Region {
    parts: Parts,
}

type Parts = SmallVec<[Rect; 1]>;

impl From<Rect> for Region {
    fn from(rect: Rect) -> Self {
        Self {
            parts: if rect.is_empty() {
                Parts::new()
            } else {
                smallvec![rect]
            },
        }
    }
}

impl Region {
    pub(crate) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub(crate) fn parts(&self) -> &[Rect] {
        &self.parts
    }

    pub(crate) fn bounds(&self) -> Rect {
        self.parts
            .iter()
            .fold(Rect::default(), |bounds, part| bounds.union(part))
    }

    pub(crate) fn contains(&self, point: Point) -> bool {
        self.parts.iter().any(|part| part.contains(point))
    }

    pub(crate) fn offset(&mut self, by: Point) {
        for part in &mut self.parts {
            *part = part.offset(by);
        }
    }

    pub(crate) fn subtract(&mut self, hole: &Rect) {
        if hole.is_empty() {
            return;
        }
        let mut left = Parts::with_capacity(self.parts.len());
        for part in self.parts.drain(..) {
            let common = part.intersection(hole);
            if common.is_empty() {
                left.push(part);
                continue;
            }
            left.extend(
                [
                    Rect::new(part.left, part.top, part.right, common.top),
                    Rect::new(part.left, common.top, common.left, common.bottom),
                    Rect::new(common.right, common.top, part.right, common.bottom),
                    Rect::new(part.left, common.bottom, part.right, part.bottom),
                ]
                .into_iter()
                .filter(|piece| !piece.is_empty()),
            );
        }
        self.parts = left;
    }

    pub(crate) fn subtract_region(&mut self, holes: &Self) {
        for hole in &holes.parts {
            self.subtract(hole);
        }
    }

    pub(crate) fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut fresh = Self::from(rect);
        for part in &self.parts {
            fresh.subtract(part);
        }
        self.parts.append(&mut fresh.parts);
    }

    pub(crate) fn from_runs(runs: impl IntoIterator<Item = Rect>) -> Self {
        let mut parts = Parts::new();
        let mut row_above: Range<usize> = 0..0;
        let mut row_start = 0;
        for run in runs {
            let is_new_row = parts[row_start..]
                .first()
                .is_some_and(|first| first.bottom != run.bottom);
            if is_new_row {
                row_above = row_start..parts.len();
                row_start = parts.len();
            }
            let above = parts[row_above.clone()].iter().position(|part| {
                (part.left, part.right, part.bottom) == (run.left, run.right, run.top)
            });
            match above {
                Some(index) => {
                    let mut part = parts.remove(row_above.start + index);
                    row_above.end -= 1;
                    row_start -= 1;
                    part.bottom = run.bottom;
                    parts.push(part);
                }
                None => parts.push(run),
            }
        }
        Self { parts }
    }

    pub(crate) fn add_region(&mut self, other: &Self) {
        for part in &other.parts {
            self.add(*part);
        }
    }

    pub(crate) fn clip(&mut self, bounds: &Rect) {
        for part in &mut self.parts {
            *part = part.intersection(bounds);
        }
        self.parts.retain(|part| !part.is_empty());
    }

    pub(crate) fn intersect_region(&mut self, other: &Self) {
        let mut common = Parts::new();
        for part in &self.parts {
            for with in &other.parts {
                let both = part.intersection(with);
                if !both.is_empty() {
                    common.push(both);
                }
            }
        }
        self.parts = common;
    }
}
