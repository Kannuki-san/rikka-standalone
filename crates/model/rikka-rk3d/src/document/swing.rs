use std::collections::BTreeSet;

use glam::Vec3;
use rikka_model_core::{Feel, Profile, SwingLimit, Weave};
use serde::{Deserialize, Serialize};

use crate::digest::{Digest, Hasher};
use crate::key::Key;
use crate::reference::ElementRef;

/// Strands of bones that swing with one feel: a head of hair, a skirt, a tail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Swing {
    pub key: Key,
    pub name: String,
    /// Each strand lists its bones from the root to the tip. Its last bone swings if it has a
    /// tail and otherwise only marks where the one before it ends. Neighbours in the list are
    /// neighbours in the weave.
    pub strands: Vec<Vec<ElementRef>>,
    #[serde(default, skip_serializing_if = "is_loose")]
    pub weave: Weave,
    /// In metres.
    pub radius: Profile,
    pub feel: Feel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SwingLimit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<ElementRef>,
    /// Bounces off other swings that do so too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meets_swings: bool,
    /// The values of the VRM file the swing came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vrm: Vec<VrmSpring>,
    /// The values of the PhysBone the swing came from, and what only VRChat understands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physbone: Option<PhysBone>,
    /// How the swing was when `vrm` and `physbone` described it. Once it differs, they are out
    /// of date and files are written from the swing itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub described: Option<Digest>,
}

fn is_loose(weave: &Weave) -> bool {
    *weave == Weave::Loose
}

impl Swing {
    /// The thickest a bone may be, in metres.
    pub const MOST_RADIUS: f32 = 1.0;

    #[must_use]
    pub fn new(key: Key, strands: Vec<Vec<ElementRef>>, feel: Feel) -> Swing {
        Swing {
            name: key.to_string(),
            key,
            strands,
            weave: Weave::Loose,
            radius: Profile::from(0.02),
            feel,
            limit: None,
            colliders: Vec::new(),
            meets_swings: false,
            vrm: Vec::new(),
            physbone: None,
            described: None,
        }
    }

    /// Every bone of every strand.
    pub fn bones(&self) -> impl Iterator<Item = &ElementRef> {
        self.strands.iter().flatten()
    }

    /// Marks `vrm` and `physbone` as describing the swing as it is now.
    pub fn mark_described(&mut self) {
        self.described = Some(self.movement());
    }

    /// Whether `vrm` and `physbone` still say how the swing moves.
    #[must_use]
    pub fn is_described(&self) -> bool {
        self.described == Some(self.movement())
    }

    /// The digest of everything that decides how the swing moves, whatever its bones are called.
    fn movement(&self) -> Digest {
        let lengths: Vec<usize> = self.strands.iter().map(Vec::len).collect();
        let values = (
            lengths,
            self.weave,
            &self.radius,
            &self.feel,
            &self.limit,
            self.colliders.len(),
            self.meets_swings,
        );
        let bytes = serde_json::to_vec(&values).expect("numbers and lists have a JSON form");
        Hasher::new().field(&bytes).finish()
    }
}

/// A chain of `VRMC_springBone`, value for value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VrmSpring {
    pub joints: Vec<VrmJoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<ElementRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VrmJoint {
    pub bone: ElementRef,
    pub radius: f32,
    pub stiffness: f32,
    pub drag: f32,
    pub gravity_power: f32,
    pub gravity_direction: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SwingLimit>,
}

/// A value along the chain: `value` times the curve, or `value` everywhere without one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    pub value: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<CurveKey>,
}

impl From<f32> for Curve {
    fn from(value: f32) -> Curve {
        Curve {
            value,
            keys: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurveKey {
    pub time: f32,
    pub value: f32,
    pub in_slope: f32,
    pub out_slope: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PhysBoneVersion {
    #[serde(rename = "1.0")]
    V1_0,
    #[default]
    #[serde(rename = "1.1")]
    V1_1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhysBoneIntegration {
    #[default]
    Simplified,
    Advanced,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MultiChild {
    #[default]
    Ignore,
    First,
    Average,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Immobile {
    #[default]
    AllMotion,
    World,
}

/// Who may do something to a PhysBone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permission {
    pub myself: bool,
    pub others: bool,
}

impl Permission {
    pub const EVERYONE: Permission = Permission {
        myself: true,
        others: true,
    };
    pub const NOBODY: Permission = Permission {
        myself: false,
        others: false,
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LimitKind {
    #[default]
    None,
    Angle,
    Hinge,
    Polar,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub kind: LimitKind,
    pub max_angle_x: Curve,
    pub max_angle_z: Curve,
    /// Pitch, roll and yaw in degrees.
    pub rotation: Vec3,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_x_keys: Vec<CurveKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_y_keys: Vec<CurveKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_z_keys: Vec<CurveKey>,
}

impl Default for Limit {
    fn default() -> Limit {
        Limit {
            kind: LimitKind::None,
            max_angle_x: Curve::from(45.0),
            max_angle_z: Curve::from(45.0),
            rotation: Vec3::ZERO,
            rotation_x_keys: Vec::new(),
            rotation_y_keys: Vec::new(),
            rotation_z_keys: Vec::new(),
        }
    }
}

/// Every setting of a VRChat PhysBone. The first bone of the swing's first strand is its root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysBone {
    pub version: PhysBoneVersion,
    pub integration: PhysBoneIntegration,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ignored: BTreeSet<ElementRef>,
    pub ignore_other_physbones: bool,
    pub endpoint: Vec3,
    pub multi_child: MultiChild,
    pub pull: Curve,
    pub spring: Curve,
    pub stiffness: Curve,
    pub gravity: Curve,
    pub gravity_falloff: Curve,
    pub immobile_kind: Immobile,
    pub immobile: Curve,
    pub collision: Permission,
    /// The curve that scales the swing's radius along the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub radius_keys: Vec<CurveKey>,
    pub limit: Limit,
    pub grabbing: Permission,
    pub posing: Permission,
    pub snap_to_hand: bool,
    pub grab_movement: f32,
    pub max_stretch: Curve,
    pub max_squish: Curve,
    pub stretch_motion: Curve,
    pub animated: bool,
    pub reset_when_disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
}

impl Default for PhysBone {
    fn default() -> PhysBone {
        PhysBone {
            version: PhysBoneVersion::V1_1,
            integration: PhysBoneIntegration::Simplified,
            ignored: BTreeSet::new(),
            ignore_other_physbones: true,
            endpoint: Vec3::ZERO,
            multi_child: MultiChild::Ignore,
            pull: Curve::from(0.2),
            spring: Curve::from(0.2),
            stiffness: Curve::from(0.2),
            gravity: Curve::default(),
            gravity_falloff: Curve::default(),
            immobile_kind: Immobile::AllMotion,
            immobile: Curve::default(),
            collision: Permission::EVERYONE,
            radius_keys: Vec::new(),
            limit: Limit::default(),
            grabbing: Permission::EVERYONE,
            posing: Permission::EVERYONE,
            snap_to_hand: false,
            grab_movement: 0.5,
            max_stretch: Curve::default(),
            max_squish: Curve::default(),
            stretch_motion: Curve::default(),
            animated: false,
            reset_when_disabled: false,
            parameter: None,
        }
    }
}
