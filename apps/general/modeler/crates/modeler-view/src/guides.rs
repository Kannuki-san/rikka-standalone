use std::f32::consts::TAU;

use glam::{Mat4, Quat, Vec3};
use rikka_model_core::{
    ColliderShape, Instance, Strand, Swing, SwingRange, Swings, along_strand, lie_along,
};
use rikka_renderer_3d::{Frame, OverlayBatch, OverlayData, OverlayDepth, OverlayLines};

const WIDTH: f32 = 1.6;
const BEHIND: f32 = 0.35;
const ROUND: usize = 24;
const BONE: [u8; 4] = [120, 150, 190, 170];
const CHOSEN: [u8; 4] = [255, 176, 46, 255];
const COLLIDER: [u8; 4] = [90, 200, 140, 120];
const MET: [u8; 4] = [90, 220, 150, 255];
const LIMIT: [u8; 4] = [236, 110, 120, 230];
const PLANE: f32 = 0.3;

/// Lines that show how a figure swings: its strands, what they bounce off and how far they may
/// turn.
#[derive(Clone, Debug, Default)]
pub struct Guides {
    lines: Vec<Vec3>,
    colors: Vec<[u8; 4]>,
}

/// From where to where a swinging bone reaches now.
#[must_use]
pub fn reach(instance: &Instance, strand: &Strand, level: usize) -> [Vec3; 2] {
    let world = instance.transform() * instance.world(strand.nodes[level]);
    let head = world.w_axis.truncate();
    let end = match strand.nodes.get(level + 1) {
        Some(next) => (instance.transform() * instance.world(*next))
            .w_axis
            .truncate(),
        None => world.transform_point3(strand.tail.unwrap_or_default()),
    };
    [head, end]
}

impl Guides {
    /// The guides of every swing, with those of the one called `chosen` in full.
    #[must_use]
    pub fn new(instance: &Instance, swings: &Swings, chosen: Option<&str>) -> Guides {
        let mut guides = Guides::default();
        let picked = swings
            .swings
            .iter()
            .find(|swing| Some(swing.name.as_str()) == chosen);
        for (index, collider) in swings.colliders.iter().enumerate() {
            let is_met = picked.is_some_and(|swing| swing.colliders.contains(&index));
            let color = if is_met { MET } else { COLLIDER };
            let world = instance.transform() * instance.world(collider.node);
            guides.collider(world, collider.shape, color);
        }
        for swing in &swings.swings {
            let is_picked = Some(swing.name.as_str()) == chosen;
            let color = if is_picked { CHOSEN } else { BONE };
            for strand in &swing.strands {
                for level in 0..strand.swinging().len() {
                    let [from, to] = reach(instance, strand, level);
                    guides.bone(from, to, color);
                }
            }
        }
        if let Some(swing) = picked {
            guides.limits(instance, swing);
        }
        guides
    }

    fn line(&mut self, from: Vec3, to: Vec3, color: [u8; 4]) {
        self.lines.extend([from, to]);
        self.colors.extend([color; 2]);
    }

    fn ring(&mut self, center: Vec3, one: Vec3, other: Vec3, from: f32, to: f32, color: [u8; 4]) {
        let at = |step: usize| {
            let angle = from + (to - from) * step as f32 / ROUND as f32;
            center + one * angle.cos() + other * angle.sin()
        };
        for step in 0..ROUND {
            self.line(at(step), at(step + 1), color);
        }
    }

    fn bone(&mut self, from: Vec3, to: Vec3, color: [u8; 4]) {
        let along = to - from;
        let (one, other) = along.normalize_or(Vec3::Y).any_orthonormal_pair();
        let waist = from + along * 0.15;
        let width = along.length() * 0.08;
        for side in [one, other, -one, -other] {
            self.line(from, waist + side * width, color);
            self.line(waist + side * width, to, color);
        }
    }

    fn collider(&mut self, world: Mat4, shape: ColliderShape, color: [u8; 4]) {
        let scale = world.x_axis.truncate().length();
        match shape {
            ColliderShape::Sphere { center, radius } => {
                let center = world.transform_point3(center);
                let radius = radius * scale;
                for (one, other) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
                    self.ring(center, one * radius, other * radius, 0.0, TAU, color);
                }
            }
            ColliderShape::Capsule { start, end, radius } => {
                let (start, end) = (world.transform_point3(start), world.transform_point3(end));
                let radius = radius * scale;
                let axis = (end - start).normalize_or(Vec3::Y);
                let (one, other) = axis.any_orthonormal_pair();
                for (center, out) in [(start, -axis), (end, axis)] {
                    self.ring(center, one * radius, other * radius, 0.0, TAU, color);
                    self.ring(center, one * radius, out * radius, 0.0, TAU / 2.0, color);
                    self.ring(center, other * radius, out * radius, 0.0, TAU / 2.0, color);
                }
                for side in [one, other, -one, -other] {
                    self.line(start + side * radius, end + side * radius, color);
                }
            }
            ColliderShape::Plane { center, normal } => {
                let center = world.transform_point3(center);
                let normal = world.transform_vector3(normal).normalize_or(Vec3::Y);
                let (one, other) = normal.any_orthonormal_pair();
                let (one, other) = (one * PLANE, other * PLANE);
                let corners = [one + other, one - other, -one - other, other - one];
                for at in 0..4 {
                    self.line(center + corners[at], center + corners[(at + 1) % 4], color);
                }
                self.line(center, center + normal * PLANE * 0.5, color);
            }
        }
    }

    fn limits(&mut self, instance: &Instance, swing: &Swing) {
        let Some(limit) = &swing.limit else {
            return;
        };
        let model = instance.model();
        let rest = model.world_transforms();
        for strand in &swing.strands {
            let count = strand.swinging().len();
            for (level, node) in strand.swinging().iter().enumerate() {
                let along = along_strand(level, count);
                let above = model.node(*node).parent;
                let (moved, still) = match above {
                    Some(above) => (instance.world(above), rest[above.index()]),
                    None => (Mat4::IDENTITY, Mat4::IDENTITY),
                };
                let own = moved * still.inverse() * rest[node.index()];
                let turn = (instance.transform() * own)
                    .to_scale_rotation_translation()
                    .1;
                let ends = rest_end(strand, level, &rest);
                let axis = ends.normalize_or(Vec3::Y);
                let space = turn * lie_along(axis) * limit.rotation;
                let [head, _] = reach(instance, strand, level);
                let size = ends.length() * 0.6;
                self.opening(head, space, size, &limit.range, along);
            }
        }
    }

    fn opening(&mut self, head: Vec3, space: Quat, size: f32, range: &SwingRange, along: f32) {
        let toward = |pitch: f32, yaw: f32| {
            space * Vec3::new(yaw.sin(), yaw.cos() * pitch.cos(), yaw.cos() * pitch.sin()) * size
        };
        match range {
            SwingRange::Cone { angle } => {
                let angle = angle.at(along);
                let center = head + space * Vec3::Y * size * angle.cos();
                let radius = size * angle.sin();
                let (one, other) = (space * Vec3::X * radius, space * Vec3::Z * radius);
                self.ring(center, one, other, 0.0, TAU, LIMIT);
                for side in [one, other, -one, -other] {
                    self.line(head, center + side, LIMIT);
                }
            }
            SwingRange::Hinge { angle } => {
                let angle = angle.at(along);
                let (one, other) = (space * Vec3::Y * size, space * Vec3::Z * size);
                self.ring(head, one, other, -angle, angle, LIMIT);
                self.line(head, head + toward(angle, 0.0), LIMIT);
                self.line(head, head + toward(-angle, 0.0), LIMIT);
            }
            SwingRange::Spherical { pitch, yaw } => {
                let (pitch, yaw) = (pitch.at(along), yaw.at(along));
                let step = |step: usize| step as f32 / ROUND as f32 * 2.0 - 1.0;
                for side in [-1.0, 1.0] {
                    for at in 0..ROUND {
                        let across = [step(at), step(at + 1)];
                        let [one, other] = across.map(|share| toward(pitch * share, yaw * side));
                        self.line(head + one, head + other, LIMIT);
                        let [one, other] = across.map(|share| toward(pitch * side, yaw * share));
                        self.line(head + one, head + other, LIMIT);
                    }
                    self.line(head, head + toward(pitch * side, yaw), LIMIT);
                    self.line(head, head + toward(pitch * side, -yaw), LIMIT);
                }
            }
        }
    }

    /// Draws the lines into a frame, faint where the figure hides them.
    pub fn draw(&self, frame: &mut Frame) {
        if self.lines.is_empty() {
            return;
        }
        let source = frame.overlay_data(&OverlayData {
            positions: &self.lines,
            colors: &self.colors,
            indices: &[],
        });
        let batch = OverlayBatch::new(source, OverlayLines::new(WIDTH));
        frame.overlay(batch.depth(OverlayDepth::Faded(BEHIND)));
    }
}

/// Where a bone ends at rest, seen from its own space.
fn rest_end(strand: &Strand, level: usize, rest: &[Mat4]) -> Vec3 {
    let own = rest[strand.nodes[level].index()];
    match strand.nodes.get(level + 1) {
        Some(next) => own
            .inverse()
            .transform_point3(rest[next.index()].w_axis.truncate()),
        None => strand.tail.unwrap_or_default(),
    }
}
