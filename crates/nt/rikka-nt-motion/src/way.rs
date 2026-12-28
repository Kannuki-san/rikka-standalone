use crate::area::{NOWHERE, around};

/// A way from one plane into another: a matrix of three rows that takes the
/// row `[x, y, 1]` to one whose last number divides the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way(pub [f32; 9]);

const NEAR: f32 = 1e-3;

impl Way {
    pub const NONE: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    /// One that keeps parallels, as `[a, b, c, d, x, y]`.
    pub const fn flat([a, b, c, d, x, y]: [f32; 6]) -> Self {
        Self([a, b, 0.0, c, d, 0.0, x, y, 1.0])
    }

    pub const fn offset(x: f32, y: f32) -> Self {
        Self::flat([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub const fn scaled(x: f32, y: f32) -> Self {
        Self::flat([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// From a rectangle, by its edges, to one whose edges are at 0 and 1.
    pub fn onto([left, top, right, bottom]: [f32; 4]) -> Self {
        Self::offset(-left, -top).then(Self::scaled(1.0 / (right - left), 1.0 / (bottom - top)))
    }

    pub fn then(self, next: Self) -> Self {
        Self(std::array::from_fn(|index| {
            let (row, column) = (index / 3, index % 3);
            (0..3)
                .map(|step| self.0[row * 3 + step] * next.0[step * 3 + column])
                .sum()
        }))
    }

    /// The way back, unless everything ends up on a line.
    pub fn inverted(self) -> Option<Self> {
        let [a, b, p, c, d, q, x, y, r] = self.0;
        let minors = [
            d * r - q * y,
            p * y - b * r,
            b * q - p * d,
            q * x - c * r,
            a * r - p * x,
            p * c - a * q,
            c * y - d * x,
            b * x - a * y,
            a * d - b * c,
        ];
        let size = a * minors[0] + b * minors[3] + p * minors[6];
        if size == 0.0 || !size.is_finite() {
            return None;
        }
        Some(Self(minors.map(|minor| minor / size)))
    }

    fn is_flat(self) -> bool {
        let [_, _, p, _, _, q, _, _, r] = self.0;
        p == 0.0 && q == 0.0 && r == 1.0
    }

    /// Whether upright rectangles stay so, and what is left or above does.
    pub fn is_upright(self) -> bool {
        let [a, b, _, c, d, ..] = self.0;
        self.is_flat() && b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0
    }

    /// Whether things show their back.
    pub fn is_turned_over(self) -> bool {
        let [a, b, p, c, d, q, x, y, r] = self.0;
        a * (d * r - q * y) - b * (c * r - q * x) + p * (c * y - d * x) < 0.0
    }

    /// The one closest to it near a point that keeps parallels, as
    /// `[a, b, c, d, x, y]`.
    pub fn flattened_at(self, [x, y]: [f32; 2]) -> [f32; 6] {
        let [a, b, p, c, d, q, ..] = self.0;
        let [across, down, depth] = self.apply(x, y);
        let depth = depth.max(NEAR);
        let (at_x, at_y) = (across / depth, down / depth);
        let [a, b, c, d] = [
            (a - at_x * p) / depth,
            (b - at_y * p) / depth,
            (c - at_x * q) / depth,
            (d - at_y * q) / depth,
        ];
        [a, b, c, d, at_x - a * x - c * y, at_y - b * x - d * y]
    }

    /// How much larger things near a point become at most.
    pub fn growth_at(self, point: [f32; 2]) -> f32 {
        let [a, b, c, d, ..] = self.flattened_at(point);
        a.hypot(b).max(c.hypot(d))
    }

    fn apply(&self, x: f32, y: f32) -> [f32; 3] {
        let [a, b, p, c, d, q, left, top, r] = self.0;
        [a * x + c * y + left, b * x + d * y + top, p * x + q * y + r]
    }

    /// Where a point goes, unless that lies behind the eye.
    pub fn apply_to_point(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [x, y, depth] = self.apply(x, y);
        (depth >= NEAR).then_some([x / depth, y / depth])
    }

    /// The upright rectangle around where one goes, by its edges.
    pub fn apply_to(&self, area: [f32; 4]) -> [f32; 4] {
        let [left, top, right, bottom] = area;
        let corners = [(left, top), (right, top), (right, bottom), (left, bottom)]
            .map(|(x, y)| self.apply(x, y));
        let mut bounds = NOWHERE;
        let mut add = |[x, y, depth]: [f32; 3]| {
            let (x, y) = (x / depth, y / depth);
            bounds = around(bounds, [x, y, x, y]);
        };
        for (index, corner) in corners.iter().enumerate() {
            let next = corners[(index + 1) % corners.len()];
            let (depth, next_depth) = (corner[2], next[2]);
            if depth >= NEAR {
                add(*corner);
            }
            if (depth >= NEAR) != (next_depth >= NEAR) {
                let share = (NEAR - depth) / (next_depth - depth);
                add(std::array::from_fn(|axis| {
                    corner[axis] + (next[axis] - corner[axis]) * share
                }));
            }
        }
        bounds
    }
}
