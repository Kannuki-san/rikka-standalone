use std::f32::consts::{FRAC_PI_2, PI};

use rikka_model_core::glam::{Quat, Vec3};

use rikka_model_core::Conversion;
use rikka_model_core::{NodeId, lie_along};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColliderShape {
    Sphere {
        offset: Vec3,
        radius: f32,
    },
    Capsule {
        offset: Vec3,
        radius: f32,
        tail: Vec3,
    },
}

impl ColliderShape {
    fn convert(&mut self, conversion: &Conversion) {
        match self {
            Self::Sphere { offset, radius } => {
                *offset = conversion.point(*offset);
                *radius *= conversion.scale();
            }
            Self::Capsule {
                offset,
                radius,
                tail,
            } => {
                *offset = conversion.point(*offset);
                *tail = conversion.point(*tail);
                *radius *= conversion.scale();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collider {
    pub node: NodeId,
    pub shape: ColliderShape,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColliderGroup {
    pub name: String,
    pub colliders: Vec<usize>,
}

/// How far a joint may turn away from its rest, as `VRMC_springBone_limit` 1.0 says it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringLimit {
    pub range: SpringRange,
    /// Turns the limit from where the shortest way lays its +Y onto the bone.
    pub rotation: Quat,
}

/// Angles in radians, to both sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpringRange {
    Cone { angle: f32 },
    Hinge { angle: f32 },
    Spherical { pitch: f32, yaw: f32 },
}

impl SpringRange {
    /// The nearest direction within the range, in the space of the limit.
    fn nearest(self, toward: Vec3) -> Vec3 {
        const SINGULAR: f32 = 1.0e-6;
        match self {
            Self::Cone { angle } => {
                let (sin, cos) = angle.clamp(0.0, PI).sin_cos();
                if toward.y >= cos {
                    return toward;
                }
                let aside = Vec3::new(toward.x, 0.0, toward.z);
                match aside.length() > SINGULAR {
                    true => aside.normalize() * sin + Vec3::Y * cos,
                    false => Vec3::new(0.0, cos, sin),
                }
            }
            Self::Hinge { angle } => {
                let flat = Vec3::new(0.0, toward.y, toward.z);
                if flat.length() <= SINGULAR {
                    return Vec3::Y;
                }
                let flat = flat.normalize();
                let (sin, cos) = angle.clamp(0.0, PI).sin_cos();
                match flat.y >= cos {
                    true => flat,
                    false if flat.z < 0.0 => Vec3::new(0.0, cos, -sin),
                    false => Vec3::new(0.0, cos, sin),
                }
            }
            Self::Spherical { pitch, yaw } => {
                let (most_pitch, most_yaw) = (pitch.clamp(0.0, PI), yaw.clamp(0.0, FRAC_PI_2));
                let turned = match toward.x.abs() >= 1.0 - SINGULAR {
                    true => 0.0,
                    false if toward.z == 0.0 && toward.y < 0.0 => PI,
                    false => toward.z.atan2(toward.y),
                };
                let leant = toward.x.clamp(-1.0, 1.0).asin();
                let (pitch_sin, pitch_cos) = turned.clamp(-most_pitch, most_pitch).sin_cos();
                let (yaw_sin, yaw_cos) = leant.clamp(-most_yaw, most_yaw).sin_cos();
                Vec3::new(yaw_sin, yaw_cos * pitch_cos, yaw_cos * pitch_sin)
            }
        }
    }
}

impl SpringLimit {
    /// The nearest direction the limit allows. Both the direction and `bone`, where the joint
    /// points at rest, are unit vectors in the space of the joint at rest.
    #[must_use]
    pub fn hold(&self, bone: Vec3, toward: Vec3) -> Vec3 {
        let space = lie_along(bone) * self.rotation;
        (space * self.range.nearest(space.inverse() * toward)).normalize_or(bone)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringJoint {
    pub node: NodeId,
    pub hit_radius: f32,
    pub stiffness: f32,
    pub gravity_power: f32,
    pub gravity_direction: Vec3,
    pub drag: f32,
    pub limit: Option<SpringLimit>,
}

impl Default for SpringJoint {
    fn default() -> Self {
        Self {
            node: NodeId(0),
            hit_radius: 0.0,
            stiffness: 1.0,
            gravity_power: 0.0,
            gravity_direction: Vec3::NEG_Y,
            drag: 0.5,
            limit: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spring {
    pub name: String,
    pub joints: Vec<SpringJoint>,
    pub collider_groups: Vec<usize>,
    pub center: Option<NodeId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpringBone {
    pub colliders: Vec<Collider>,
    pub collider_groups: Vec<ColliderGroup>,
    pub springs: Vec<Spring>,
}

impl SpringBone {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.springs.is_empty() && self.colliders.is_empty()
    }

    pub(crate) fn convert(&mut self, conversion: &Conversion) {
        for collider in &mut self.colliders {
            collider.shape.convert(conversion);
        }
        for spring in &mut self.springs {
            for joint in &mut spring.joints {
                joint.hit_radius *= conversion.scale();
                joint.gravity_direction = conversion
                    .vector(joint.gravity_direction)
                    .normalize_or(Vec3::NEG_Y);
                if let Some(limit) = &mut joint.limit {
                    limit.rotation = conversion.rotation(limit.rotation);
                }
            }
        }
    }
}
