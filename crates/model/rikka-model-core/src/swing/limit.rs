use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::Profile;

/// How far a bone may turn away from where it points at rest. The shapes and their orientation
/// are those of `VRMC_springBone_limit` 1.0: the limit opens along its own +Y, which the shortest
/// turn lays onto the bone, and `rotation` turns it from there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwingLimit {
    pub range: SwingRange,
    pub rotation: Quat,
}

/// Angles are in radians and count to both sides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SwingRange {
    Cone {
        angle: Profile,
    },
    /// Turns about the limit's X axis alone.
    Hinge {
        angle: Profile,
    },
    /// Pitch turns about the limit's X axis, yaw leans towards it.
    Spherical {
        pitch: Profile,
        yaw: Profile,
    },
}

impl SwingLimit {
    #[must_use]
    pub fn cone(angle: impl Into<Profile>) -> SwingLimit {
        SwingLimit {
            range: SwingRange::Cone {
                angle: angle.into(),
            },
            rotation: Quat::IDENTITY,
        }
    }
}

/// The shortest turn that lays +Y onto a bone, given as a unit vector. A limit opens there before
/// its own rotation turns it.
#[must_use]
pub fn lie_along(bone: Vec3) -> Quat {
    match bone.y <= -1.0 + 1.0e-6 {
        true => Quat::from_xyzw(1.0, 0.0, 0.0, 0.0),
        false => Quat::from_rotation_arc(Vec3::Y, bone),
    }
}
