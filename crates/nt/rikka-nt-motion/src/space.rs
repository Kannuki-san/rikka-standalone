use crate::Way;

/// A matrix of four rows that takes a point, as a row, into another space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space(pub [f32; 16]);

impl Space {
    pub const NONE: Self = Self([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    pub fn offset([x, y, z]: [f32; 3]) -> Self {
        let mut space = Self::NONE;
        space.0[12..15].copy_from_slice(&[x, y, z]);
        space
    }

    fn around(self, center: [f32; 3]) -> Self {
        Self::offset(center.map(|side| -side))
            .then(&self)
            .then(&Self::offset(center))
    }

    pub fn scaled([x, y, z]: [f32; 3], center: [f32; 3]) -> Self {
        let mut space = Self::NONE;
        (space.0[0], space.0[5], space.0[10]) = (x, y, z);
        space.around(center)
    }

    /// Turns by radians around an axis through a center.
    pub fn turned(angle: f32, axis: [f32; 3], center: [f32; 3]) -> Self {
        let (sin, cos) = angle.sin_cos();
        let len = axis.iter().map(|part| part * part).sum::<f32>().sqrt();
        let [x, y, z] = axis.map(|part| if len == 0.0 { 0.0 } else { part / len });
        let rest = 1.0 - cos;
        Self([
            cos + x * x * rest,
            x * y * rest + z * sin,
            x * z * rest - y * sin,
            0.0,
            x * y * rest - z * sin,
            cos + y * y * rest,
            y * z * rest + x * sin,
            0.0,
            x * z * rest + y * sin,
            y * z * rest - x * sin,
            cos + z * z * rest,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
        .around(center)
    }

    /// Turns in the plane by degrees, clockwise.
    pub fn turned_flat(angle: f32, [x, y]: [f32; 2]) -> Self {
        Self::turned(angle.to_radians(), [0.0, 0.0, 1.0], [x, y, 0.0])
    }

    /// Turns as a quaternion tells.
    pub fn oriented([x, y, z, w]: [f32; 4]) -> Self {
        Self([
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
            0.0,
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
            0.0,
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }

    /// Leans by degrees across and down.
    pub fn skewed([x, y]: [f32; 2], [center_x, center_y]: [f32; 2]) -> Self {
        let mut space = Self::NONE;
        space.0[4] = x.to_radians().tan();
        space.0[1] = y.to_radians().tan();
        space.around([center_x, center_y, 0.0])
    }

    /// Of the plane, as `[a, b, c, d, x, y]`.
    pub fn flat([a, b, c, d, x, y]: [f32; 6]) -> Self {
        let mut space = Self::NONE;
        space.0[..2].copy_from_slice(&[a, b]);
        space.0[4..6].copy_from_slice(&[c, d]);
        space.0[12..14].copy_from_slice(&[x, y]);
        space
    }

    /// The way back of [`Self::flat`].
    pub fn flattened(&self) -> [f32; 6] {
        [0, 1, 4, 5, 12, 13].map(|index| self.0[index])
    }

    pub fn then(&self, next: &Self) -> Self {
        Self(std::array::from_fn(|index| {
            let (row, column) = (index / 4, index % 4);
            (0..4)
                .map(|step| self.0[row * 4 + step] * next.0[step * 4 + column])
                .sum()
        }))
    }

    pub fn inverted(&self) -> Option<Self> {
        const SIDE: usize = 4;
        let mut left = self.0;
        let mut right = Self::NONE.0;
        for column in 0..SIDE {
            let pivot = (column..SIDE).max_by(|one, other| {
                let size = |row: &usize| left[row * SIDE + column].abs();
                size(one).total_cmp(&size(other))
            })?;
            let factor = left[pivot * SIDE + column];
            if factor == 0.0 || !factor.is_finite() {
                return None;
            }
            for index in 0..SIDE {
                left.swap(column * SIDE + index, pivot * SIDE + index);
                right.swap(column * SIDE + index, pivot * SIDE + index);
                left[column * SIDE + index] /= factor;
                right[column * SIDE + index] /= factor;
            }
            for row in (0..SIDE).filter(|row| *row != column) {
                let share = left[row * SIDE + column];
                for index in 0..SIDE {
                    left[row * SIDE + index] -= share * left[column * SIDE + index];
                    right[row * SIDE + index] -= share * right[column * SIDE + index];
                }
            }
        }
        Some(Self(right))
    }

    /// What it does to points at depth 0.
    pub fn plane(&self) -> Way {
        Way([0, 1, 3, 4, 5, 7, 12, 13, 15].map(|index| self.0[index]))
    }
}
