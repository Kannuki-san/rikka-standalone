//! Rectangles by their left, upper, right and lower edge.

pub fn overlap(one: [f32; 4], other: [f32; 4]) -> [f32; 4] {
    [
        one[0].max(other[0]),
        one[1].max(other[1]),
        one[2].min(other[2]),
        one[3].min(other[3]),
    ]
}

/// The smallest rectangle around two.
pub fn around(one: [f32; 4], other: [f32; 4]) -> [f32; 4] {
    [
        one[0].min(other[0]),
        one[1].min(other[1]),
        one[2].max(other[2]),
        one[3].max(other[3]),
    ]
}

pub fn is_empty([left, top, right, bottom]: [f32; 4]) -> bool {
    left >= right || top >= bottom
}

/// Whether a point lies within a rectangle.
pub fn contains([left, top, right, bottom]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    (left..right).contains(&x) && (top..bottom).contains(&y)
}

/// A rectangle whose edges lie further out.
pub fn grown([left, top, right, bottom]: [f32; 4], by: f32) -> [f32; 4] {
    [left - by, top - by, right + by, bottom + by]
}

/// A clip that lets everything through.
pub const EVERYWHERE: [f32; 4] = [
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
    f32::INFINITY,
    f32::INFINITY,
];

/// A rectangle around nothing.
pub const NOWHERE: [f32; 4] = [
    f32::INFINITY,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
];
