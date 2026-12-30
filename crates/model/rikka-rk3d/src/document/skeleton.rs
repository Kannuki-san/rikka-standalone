use glam::{Quat, Vec3};
use rikka_model_core::{ColliderShape, HumanBone};
use serde::{Deserialize, Serialize};

use super::{Constraint, ConstraintStage, Names};
use crate::key::Key;
use crate::reference::ElementRef;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestPose {
    T,
    A,
    #[default]
    Other,
}

/// The bones of the body, with the constraints and collision shapes that stay when every
/// outfit is taken off.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skeleton {
    pub rest_pose: RestPose,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bones: Vec<Bone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<Collider>,
    /// How programs list the bones for those who move them by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<BoneGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoneGroup {
    pub key: Key,
    pub name: String,
    #[serde(default, skip_serializing_if = "Names::is_empty")]
    pub names: Names,
    pub bones: Vec<ElementRef>,
}

/// What a hand may do with a bone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handle {
    pub turns: bool,
    pub moves: bool,
    pub shown: bool,
    /// Shown but left alone when this is false.
    pub used: bool,
    /// The only axis it turns about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<Vec3>,
    /// The directions of its own x and z axes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_axes: Option<[Vec3; 2]>,
}

impl Default for Handle {
    fn default() -> Handle {
        Handle {
            turns: true,
            moves: false,
            shown: true,
            used: true,
            axis: None,
            local_axes: None,
        }
    }
}

fn is_first(stage: &ConstraintStage) -> bool {
    *stage == ConstraintStage::default()
}

pub(super) fn is_zero(order: &i32) -> bool {
    *order == 0
}

/// A bone at rest, which is also how meshes are bound to it. It has no scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bone {
    pub key: Key,
    pub name: String,
    #[serde(default, skip_serializing_if = "Names::is_empty")]
    pub names: Names,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ElementRef>,
    pub translation: Vec3,
    pub rotation: Quat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human: Option<HumanBone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<Handle>,
    /// Bones are worked out stage by stage and in rising order, parents first within one order.
    #[serde(default, skip_serializing_if = "is_first")]
    pub stage: ConstraintStage,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub order: i32,
}

impl Bone {
    #[must_use]
    pub fn new(key: Key, name: impl Into<String>, parent: Option<ElementRef>) -> Bone {
        Bone {
            key,
            name: name.into(),
            names: Names::new(),
            parent,
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            tail: None,
            human: None,
            handle: None,
            stage: ConstraintStage::default(),
            order: 0,
        }
    }
}

/// A shape swinging parts bounce off, in the space of its bone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collider {
    pub key: Key,
    pub name: String,
    pub bone: ElementRef,
    pub shape: ColliderShape,
    /// Pushes inwards, so that swinging parts stay inside the shape.
    pub inside: bool,
}

impl Collider {
    #[must_use]
    pub fn new(key: Key, bone: ElementRef, shape: ColliderShape) -> Collider {
        Collider {
            name: key.to_string(),
            key,
            bone,
            shape,
            inside: false,
        }
    }
}
