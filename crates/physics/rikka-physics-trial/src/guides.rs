use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3};
use rikka_model_core::NodeId;
use rikka_physics_bones::RigForm;

use crate::trial::Trial;

const ROUND: usize = 24;
const PLANE: f32 = 0.3;
const BONE: [u8; 4] = [120, 150, 190, 200];
const SWINGING_BONE: [u8; 4] = [255, 176, 46, 255];
const COLLIDER: [u8; 4] = [90, 200, 140, 170];
const SWINGING_SHAPE: [u8; 4] = [255, 176, 46, 110];

/// What to draw over a figure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Aids {
    /// The bones that move the surface, those that swing in another color.
    pub bones: bool,
    /// The shapes that swing and those they bounce off.
    pub shapes: bool,
}

/// Lines over a figure as it stands now.
#[derive(Clone, Debug, Default)]
pub struct Guides {
    points: Vec<Vec3>,
    colors: Vec<[u8; 4]>,
}

impl Guides {
    #[must_use]
    pub fn new(trial: &Trial, aids: Aids) -> Guides {
        let mut guides = Guides::default();
        let instance = trial.instance();
        let place = |node: NodeId| instance.transform() * instance.world(node);
        if aids.bones {
            for link in trial.skeleton() {
                guides.bone(link.map(|node| place(node).w_axis.truncate()), BONE);
            }
            for reached in trial.reached() {
                guides.bone(reached.ends, SWINGING_BONE);
            }
        }
        if aids.shapes {
            for shape in trial.shapes() {
                let bone = shape.node.map_or(Mat4::IDENTITY, place);
                let color = if shape.swings {
                    SWINGING_SHAPE
                } else {
                    COLLIDER
                };
                guides.shape(bone * shape.frame, shape.form, color);
            }
        }
        guides
    }

    /// Two points for every line.
    #[must_use]
    pub fn points(&self) -> &[Vec3] {
        &self.points
    }

    /// The color of every point, in sRGB.
    #[must_use]
    pub fn colors(&self) -> &[[u8; 4]] {
        &self.colors
    }

    fn line(&mut self, from: Vec3, to: Vec3, color: [u8; 4]) {
        self.points.extend([from, to]);
        self.colors.extend([color; 2]);
    }

    fn bone(&mut self, [from, to]: [Vec3; 2], color: [u8; 4]) {
        let along = to - from;
        let (one, other) = along.normalize_or(Vec3::Y).any_orthonormal_pair();
        let waist = from + along * 0.15;
        let width = along.length() * 0.08;
        for side in [one, other, -one, -other] {
            self.line(from, waist + side * width, color);
            self.line(waist + side * width, to, color);
        }
    }

    fn arc(&mut self, frame: Mat4, center: Vec3, [one, other]: [Vec3; 2], to: f32, color: [u8; 4]) {
        let at = |step: usize| {
            let (sin, cos) = (to * step as f32 / ROUND as f32).sin_cos();
            frame.transform_point3(center + one * cos + other * sin)
        };
        for step in 0..ROUND {
            self.line(at(step), at(step + 1), color);
        }
    }

    fn shape(&mut self, frame: Mat4, form: RigForm, color: [u8; 4]) {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        match form {
            RigForm::Sphere { radius } => {
                for [one, other] in [[x, y], [y, z], [z, x]] {
                    self.arc(
                        frame,
                        Vec3::ZERO,
                        [one * radius, other * radius],
                        TAU,
                        color,
                    );
                }
            }
            RigForm::Capsule {
                radius,
                half_height,
            } => {
                for out in [y, -y] {
                    let center = out * half_height;
                    self.arc(frame, center, [x * radius, z * radius], TAU, color);
                    self.arc(frame, center, [x * radius, out * radius], PI, color);
                    self.arc(frame, center, [z * radius, out * radius], PI, color);
                }
                for side in [x, z, -x, -z] {
                    let ends = [y, -y]
                        .map(|out| frame.transform_point3(side * radius + out * half_height));
                    self.line(ends[0], ends[1], color);
                }
            }
            RigForm::Box { half_extents } => {
                for (along, one, other) in [(x, y, z), (y, z, x), (z, x, y)] {
                    for (one, other) in [(one, other), (one, -other), (-one, other), (-one, -other)]
                    {
                        let ends = [along, -along].map(|along| {
                            frame.transform_point3((along + one + other) * half_extents)
                        });
                        self.line(ends[0], ends[1], color);
                    }
                }
            }
            RigForm::Plane => {
                let corners = [x + z, x - z, -x - z, z - x]
                    .map(|corner| frame.transform_point3(corner * PLANE));
                for at in 0..4 {
                    self.line(corners[at], corners[(at + 1) % 4], color);
                }
                let above = [Vec3::ZERO, y * PLANE * 0.5].map(|at| frame.transform_point3(at));
                self.line(above[0], above[1], color);
            }
        }
    }
}
