use std::collections::{BTreeMap, BTreeSet};

use ade_model_figure::Surface;
use glam::Vec3;
use rikka_renderer_3d::{Camera, Frame, OverlayBatch, OverlayData, OverlayDepth, OverlayLines};
use rikka_rk3d::{Document, PartRef};
use rikka_spatial::{Culling, Ray, intersect_ray_triangle};

const WIDTH: f32 = 1.6;
const MOST_LINES: usize = 60_000;
const LIFT: f32 = 0.003;
const BEHIND: f32 = 0.15;

/// A place on what is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub part: PartRef,
    /// Where it is seen now, in the pose that is shown.
    pub seen: Vec3,
    /// Where it lies on the model at rest, which is what steps go by.
    pub rest: Vec3,
}

/// The nearest place a ray meets. `surfaces` show `document` in some pose.
#[must_use]
pub fn spot(document: &Document, surfaces: &[Surface], ray: &Ray) -> Option<Spot> {
    let hits = surfaces.iter().flat_map(|surface| {
        surface.triangles.iter().filter_map(move |triangle| {
            let corners = triangle.map(|point| surface.positions[point as usize]);
            let hit = intersect_ray_triangle(ray, corners, f32::INFINITY, Culling::None)?;
            Some((surface, triangle, hit))
        })
    });
    let (surface, triangle, hit) =
        hits.min_by(|one, other| one.2.distance.total_cmp(&other.2.distance))?;
    let resting = &document.part(&surface.place)?.mesh.positions;
    let rest = triangle.iter().zip(hit.barycentric.to_array());
    let rest = rest
        .map(|(point, share)| Some(*resting.get(*point as usize)? * share))
        .sum::<Option<Vec3>>()?;
    Some(Spot {
        part: surface.place.clone(),
        seen: ray.at(hit.distance),
        rest,
    })
}

/// How much of a part is meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Extent {
    Whole,
    /// Points of its mesh, by their places.
    Points(BTreeSet<u32>),
}

impl Extent {
    fn touches(&self, triangle: [u32; 3]) -> bool {
        match self {
            Extent::Whole => true,
            Extent::Points(points) => triangle.iter().any(|point| points.contains(point)),
        }
    }
}

/// The edges around some points of what is shown, to be lit up.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    lines: Vec<Vec3>,
}

impl Trace {
    /// Takes the edges of every shown triangle that some of the parts reach.
    #[must_use]
    pub fn of(surfaces: &[Surface], parts: &BTreeMap<PartRef, Extent>) -> Trace {
        let mut lines = Vec::new();
        for surface in surfaces {
            let Some(extent) = parts.get(&surface.place) else {
                continue;
            };
            for &triangle in &surface.triangles {
                if !extent.touches(triangle) {
                    continue;
                }
                let at = triangle.map(|point| surface.positions[point as usize]);
                lines.extend([at[0], at[1], at[1], at[2], at[2], at[0]]);
                if lines.len() >= MOST_LINES * 2 {
                    return Trace { lines };
                }
            }
        }
        Trace { lines }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Draws the edges a little in front of the surface they lie on.
    pub fn draw(&self, frame: &mut Frame, camera: &Camera, color: [u8; 4]) {
        if self.lines.is_empty() || color[3] == 0 {
            return;
        }
        let colors = vec![color; self.lines.len()];
        let source = frame.overlay_data(&OverlayData {
            positions: &self.lines,
            colors: &colors,
            indices: &[],
        });
        let batch = OverlayBatch::new(source, OverlayLines::new(WIDTH));
        let distance = camera.position().distance(self.lines[0]).max(LIFT);
        frame.overlay(
            batch
                .depth(OverlayDepth::Faded(BEHIND))
                .bias(LIFT / distance),
        );
    }
}
