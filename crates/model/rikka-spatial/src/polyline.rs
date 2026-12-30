use glam::Vec3;

use crate::closest::closest_point_on_segment;

/// A run of straight pieces, measured along its length.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    points: Vec<Vec3>,
    along: Vec<f32>,
}

/// The place on a [`Polyline`] that is closest to a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PolylinePoint {
    pub point: Vec3,
    pub distance: f32,
    /// How much of the length lies before it, from 0 to 1.
    pub share: f32,
    /// The piece it lies on, counted from 0.
    pub segment: usize,
    /// How far along that piece it lies, from 0 to 1.
    pub parameter: f32,
}

impl Polyline {
    pub fn new(points: impl IntoIterator<Item = Vec3>) -> Polyline {
        let points: Vec<Vec3> = points.into_iter().collect();
        let mut length = 0.0;
        let mut along = Vec::with_capacity(points.len());
        for (index, point) in points.iter().enumerate() {
            if let Some(before) = index.checked_sub(1) {
                length += points[before].distance(*point);
            }
            along.push(length);
        }
        Polyline { points, along }
    }

    pub fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// The ends of one of its pieces, counted from 0.
    pub fn piece(&self, segment: usize) -> Option<[Vec3; 2]> {
        Some([*self.points.get(segment)?, *self.points.get(segment + 1)?])
    }

    /// How much of the length lies before one of its points, from 0 to 1.
    pub fn share(&self, index: usize) -> Option<f32> {
        let along = self.along.get(index)?;
        Some(along / self.length().max(f32::MIN_POSITIVE))
    }

    pub fn shares(&self) -> impl Iterator<Item = f32> + '_ {
        (0..self.points.len()).filter_map(|index| self.share(index))
    }

    /// Which of its points is nearest to a share of the length.
    pub fn nearest_to_share(&self, share: f32) -> Option<usize> {
        self.shares()
            .map(|at| (at - share).abs())
            .enumerate()
            .min_by(|one, other| one.1.total_cmp(&other.1))
            .map(|(index, _)| index)
    }

    /// The first of the closest places, or none on a line of fewer than two points.
    pub fn closest(&self, point: Vec3) -> Option<PolylinePoint> {
        let whole = self.length().max(f32::MIN_POSITIVE);
        self.points
            .windows(2)
            .enumerate()
            .map(|(segment, pair)| {
                let near = closest_point_on_segment(point, pair[0], pair[1]);
                PolylinePoint {
                    point: near.point,
                    distance: near.point.distance(point),
                    share: (self.along[segment] + near.point.distance(pair[0])) / whole,
                    segment,
                    parameter: near.parameter,
                }
            })
            .min_by(|one, other| one.distance.total_cmp(&other.distance))
    }
}
