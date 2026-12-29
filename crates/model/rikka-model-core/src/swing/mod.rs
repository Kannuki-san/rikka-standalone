mod feel;
mod limit;
mod profile;
mod weave;

use glam::Vec3;
use serde::{Deserialize, Serialize};

pub use feel::{Feel, SwingKind};
pub use limit::{SwingLimit, SwingRange, lie_along};
pub use profile::{Profile, ProfileKey, along_strand};
pub use weave::{Panel, Weave};

use crate::coordinates::Conversion;
use crate::extension::Extension;
use crate::node::NodeId;
use crate::rig_facts::RigFacts;

/// A shape swings bounce off, in the space of its bone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ColliderShape {
    Sphere { center: Vec3, radius: f32 },
    Capsule { start: Vec3, end: Vec3, radius: f32 },
    Plane { center: Vec3, normal: Vec3 },
}

impl ColliderShape {
    fn convert(&mut self, conversion: &Conversion) {
        match self {
            Self::Sphere { center, radius } => {
                *center = conversion.point(*center);
                *radius *= conversion.scale();
            }
            Self::Capsule { start, end, radius } => {
                *start = conversion.point(*start);
                *end = conversion.point(*end);
                *radius *= conversion.scale();
            }
            Self::Plane { center, normal } => {
                *center = conversion.point(*center);
                *normal = conversion.vector(*normal).normalize_or(Vec3::Y);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingCollider {
    pub node: NodeId,
    pub shape: ColliderShape,
    /// Keeps swings within the shape instead of out of it.
    pub inside: bool,
}

/// Bones that hang one from another, the root first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strand {
    pub nodes: Vec<NodeId>,
    /// Where the last bone ends, in its own space. Without it the last bone does not swing and
    /// only marks where the one before it ends.
    pub tail: Option<Vec3>,
}

impl Strand {
    /// The bones that swing.
    #[must_use]
    pub fn swinging(&self) -> &[NodeId] {
        match self.tail {
            Some(_) => &self.nodes,
            None => &self.nodes[..self.nodes.len().saturating_sub(1)],
        }
    }
}

/// Strands that swing with one feel: a head of hair, a skirt, a tail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swing {
    /// Unique within the model.
    pub name: String,
    /// Neighbours in the list are neighbours in the weave.
    pub strands: Vec<Strand>,
    pub weave: Weave,
    /// In metres.
    pub radius: Profile,
    pub feel: Feel,
    pub limit: Option<SwingLimit>,
    /// Places in [`Swings::colliders`].
    pub colliders: Vec<usize>,
    /// Bounces off other swings that do so too.
    pub meets_swings: bool,
}

/// How the bones of a model swing, in physical terms that no file format prescribes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swings {
    pub swings: Vec<Swing>,
    pub colliders: Vec<SwingCollider>,
}

impl Swings {
    /// The gravity a [`Feel`] is tuned for, in metres per second squared. It is what MMD uses.
    pub const GRAVITY: f32 = 7.84;

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.swings.is_empty()
    }
}

impl Extension for Swings {
    const NAME: &'static str = "swings";

    fn convert(&mut self, conversion: &Conversion) {
        for swing in &mut self.swings {
            swing.radius.value *= conversion.scale();
            for strand in &mut swing.strands {
                strand.tail = strand.tail.map(|tail| conversion.point(tail));
            }
            if let Some(limit) = &mut swing.limit {
                limit.rotation = conversion.rotation(limit.rotation);
            }
        }
        for collider in &mut self.colliders {
            collider.shape.convert(conversion);
        }
    }

    fn describe_rig(&self, facts: &mut RigFacts) {
        let strands = self.swings.iter().flat_map(|swing| &swing.strands);
        facts
            .swinging
            .extend(strands.flat_map(Strand::swinging).copied());
    }
}
