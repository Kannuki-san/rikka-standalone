mod guess;
mod pmx;
mod rigid;
mod shapes;
mod skin;
mod springs;
mod strands;

use glam::{Mat4, Quat, Vec3};
use rikka_humanoid::Anatomy;
use rikka_mmd::Pmx;
use rikka_model_core::{Model, NodeId, Swings};
use rikka_vrm::Vrm;

pub use guess::{body_colliders, guess_swings};
pub use shapes::{RigBone, RigForm, RigShape};

pub(crate) use rigid::{FLOOR_GROUP, PartMotion, PartShape, RigidRig, Span};
pub(crate) use springs::{ColliderShape, SpringLink, SpringRig};
pub(crate) use strands::{Holder, Reach, StrandCollider, StrandPart, StrandRig, StrandShape};

/// What a rig was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RigSource {
    Empty,
    /// The model's own [`Swings`].
    Swings,
    PmxBodies,
    VrmSprings,
    /// The swings [`guess_swings`] found.
    Guess,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigCounts {
    pub bodies: usize,
    pub joints: usize,
    pub chains: usize,
    pub bones: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Engine {
    Empty,
    Rigid(RigidRig),
    Springs(SpringRig),
    Strands(StrandRig),
}

#[derive(Clone, Debug)]
pub struct BoneRig {
    source: RigSource,
    engine: Engine,
    driven: Vec<NodeId>,
}

impl BoneRig {
    #[must_use]
    pub fn from_model(model: &Model, anatomy: &Anatomy) -> BoneRig {
        if let Some(rig) = model.extensions.get::<Swings>() {
            let rig = BoneRig::from_swings(model, rig);
            if !rig.is_empty() {
                return rig;
            }
        }
        let rest = model.world_transforms();
        let pmx = model
            .extensions
            .get::<Pmx>()
            .map(|pmx| pmx::rig(pmx).attach(&rest))
            .filter(|rig| !rig.parts.is_empty());
        if let Some(rig) = pmx {
            return BoneRig::new(RigSource::PmxBodies, Engine::Rigid(rig));
        }
        let springs = model
            .extensions
            .get::<Vrm>()
            .map(|vrm| springs::rig(model, vrm, &rest))
            .filter(|rig| !rig.chains.is_empty());
        if let Some(rig) = springs {
            return BoneRig::new(RigSource::VrmSprings, Engine::Springs(rig));
        }
        let guessed = BoneRig::from_swings(model, &guess_swings(model, anatomy));
        match guessed.is_empty() {
            true => guessed,
            false => BoneRig {
                source: RigSource::Guess,
                ..guessed
            },
        }
    }

    /// A rig that swings the bones of a model in ways of the caller's choice.
    #[must_use]
    pub fn from_swings(model: &Model, swings: &Swings) -> BoneRig {
        let rig = strands::rig(model, swings, &model.world_transforms());
        match rig.parts.is_empty() {
            true => BoneRig::new(RigSource::Empty, Engine::Empty),
            false => BoneRig::new(RigSource::Swings, Engine::Strands(rig)),
        }
    }

    fn new(source: RigSource, engine: Engine) -> BoneRig {
        let mut driven: Vec<NodeId> = match &engine {
            Engine::Empty => Vec::new(),
            Engine::Rigid(rig) => rig
                .parts
                .iter()
                .filter(|part| part.motion != PartMotion::Follow)
                .filter_map(|part| part.node)
                .collect(),
            Engine::Springs(rig) => rig
                .chains
                .iter()
                .flat_map(|chain| chain.links.iter().map(|link| link.head))
                .collect(),
            Engine::Strands(rig) => rig.parts.iter().map(|part| part.node).collect(),
        };
        driven.sort_unstable();
        driven.dedup();
        BoneRig {
            source,
            engine,
            driven,
        }
    }

    #[must_use]
    pub fn source(&self) -> RigSource {
        self.source
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.source == RigSource::Empty
    }

    #[must_use]
    pub fn counts(&self) -> RigCounts {
        let bones = self.driven.len();
        match &self.engine {
            Engine::Empty => RigCounts::default(),
            Engine::Rigid(rig) => RigCounts {
                bodies: rig.parts.len(),
                joints: rig.joints.len(),
                chains: 0,
                bones,
            },
            Engine::Springs(rig) => RigCounts {
                bodies: 0,
                joints: rig.chains.iter().map(|chain| chain.links.len()).sum(),
                chains: rig.chains.len(),
                bones,
            },
            Engine::Strands(rig) => RigCounts {
                bodies: rig.parts.len(),
                joints: rig.parts.len() + rig.links.len(),
                chains: rig.strands,
                bones,
            },
        }
    }

    #[must_use]
    pub fn driven_nodes(&self) -> &[NodeId] {
        &self.driven
    }

    #[must_use]
    pub fn drives(&self, node: NodeId) -> bool {
        self.driven.binary_search(&node).is_ok()
    }

    pub(crate) fn engine(&self) -> &Engine {
        &self.engine
    }
}

fn rigid_part(world: Mat4) -> (Vec3, Quat) {
    let (_, rotation, translation) = world.to_scale_rotation_translation();
    (translation, rotation.normalize())
}
