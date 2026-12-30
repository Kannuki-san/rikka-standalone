use glam::Vec3;
use rikka_humanoid::Anatomy;
use rikka_model_core::{HumanBone, Instance, NodeId};
use rikka_physics_tailor::Limb;
use rikka_spatial::Polyline;

const AGAINST: f32 = -0.2;
const LIMBS: [(Limb, [HumanBone; 4]); 4] = [
    (
        Limb::LeftArm,
        [
            HumanBone::LeftUpperArm,
            HumanBone::LeftLowerArm,
            HumanBone::LeftHand,
            HumanBone::LeftMiddleDistal,
        ],
    ),
    (
        Limb::RightArm,
        [
            HumanBone::RightUpperArm,
            HumanBone::RightLowerArm,
            HumanBone::RightHand,
            HumanBone::RightMiddleDistal,
        ],
    ),
    (
        Limb::LeftLeg,
        [
            HumanBone::LeftUpperLeg,
            HumanBone::LeftLowerLeg,
            HumanBone::LeftFoot,
            HumanBone::LeftToes,
        ],
    ),
    (
        Limb::RightLeg,
        [
            HumanBone::RightUpperLeg,
            HumanBone::RightLowerLeg,
            HumanBone::RightFoot,
            HumanBone::RightToes,
        ],
    ),
];

pub(crate) struct Ways {
    hips: Option<NodeId>,
    limbs: Vec<(Limb, Vec<NodeId>)>,
}

pub(crate) struct Way {
    limb: Limb,
    line: Polyline,
}

impl Ways {
    pub(crate) fn new(anatomy: &Anatomy) -> Ways {
        let limbs = LIMBS.into_iter().map(|(limb, bones)| {
            let nodes = bones.into_iter().filter_map(|bone| anatomy.node(bone));
            (limb, nodes.collect())
        });
        Ways {
            hips: anatomy.node(HumanBone::Hips),
            limbs: limbs.collect(),
        }
    }

    pub(crate) fn middle(&self, instance: &Instance) -> Option<Vec3> {
        let hips = instance.worlds()[self.hips?.index()];
        Some((instance.transform() * hips).w_axis.truncate())
    }

    pub(crate) fn off(&self, instance: &Instance, along: Vec3) -> Vec<Way> {
        let (place, worlds) = (instance.transform(), instance.worlds());
        self.limbs
            .iter()
            .filter_map(|(limb, nodes)| {
                let points: Vec<Vec3> = nodes
                    .iter()
                    .map(|node| (place * worlds[node.index()]).w_axis.truncate())
                    .collect();
                let whole = *points.last()? - *points.first()?;
                let leads_off = whole.try_normalize()?.dot(along) > AGAINST;
                leads_off.then(|| Way {
                    limb: *limb,
                    line: Polyline::new(points),
                })
            })
            .collect()
    }
}

impl Way {
    pub(crate) fn limb(&self) -> Limb {
        self.limb
    }

    pub(crate) fn toward(&self, at: Vec3) -> Option<Vec3> {
        let nearest = self.line.closest(at)?;
        let [from, to] = self.line.piece(nearest.segment)?;
        (to - from).try_normalize()
    }

    pub(crate) fn is_past(&self, at: Vec3) -> bool {
        self.line
            .closest(at)
            .is_none_or(|nearest| nearest.share >= 1.0)
    }
}
