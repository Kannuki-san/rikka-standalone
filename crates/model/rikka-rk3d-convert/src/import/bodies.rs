use std::collections::BTreeMap;

use glam::Vec3;
use rikka_mmd::{Pmx, PmxPhysics, PmxRigidBody, PmxShape};
use rikka_model_core::{HumanBone, PartSlot};
use rikka_rk3d::{
    Collider, ColliderShape, ElementRef, KeyMaker, PartRef, Profile, Swing, SwingKind, SwingLimit,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Reading;

const LONG_HAIR: f32 = 0.2;
const NARROWEST: f32 = 0.05;
const WIDEST: f32 = 1.5;
const SHORTEST: f32 = 1e-3;

struct Chain {
    bones: Vec<usize>,
    hangs_on_another: bool,
    tail: Vec3,
    length: f32,
    radii: Vec<f32>,
    angles: Vec<f32>,
}

fn thickness(body: &PmxRigidBody) -> f32 {
    let size = body.size.abs();
    match body.shape {
        PmxShape::Sphere | PmxShape::Capsule => size.x,
        PmxShape::Box => size.min_element(),
    }
}

fn shape_of(body: &PmxRigidBody) -> ColliderShape {
    let size = body.size.abs();
    let along = |axis: Vec3, half: f32, radius: f32| {
        let reach = body.rotation * axis * half;
        ColliderShape::Capsule {
            start: body.position - reach,
            end: body.position + reach,
            radius,
        }
    };
    match body.shape {
        PmxShape::Sphere => ColliderShape::Sphere {
            center: body.position,
            radius: size.x,
        },
        PmxShape::Capsule => along(Vec3::Y, size.y * 0.5, size.x),
        PmxShape::Box => {
            let (axis, longest) = [(Vec3::X, size.x), (Vec3::Y, size.y), (Vec3::Z, size.z)]
                .into_iter()
                .max_by(|(_, one), (_, other)| one.total_cmp(other))
                .unwrap_or((Vec3::Y, size.y));
            let radius = (size.element_sum() - longest) * 0.5;
            along(axis, (longest - radius).max(0.0), radius)
        }
    }
}

impl Reading<'_> {
    pub(super) fn pmx_swings(&mut self, source: &Pmx) {
        let bone_of = |body: &PmxRigidBody| {
            let bone = source.bones.get(body.bone?)?;
            self.bones.index(bone.node)
        };
        let mut falling: BTreeMap<usize, usize> = BTreeMap::new();
        let mut walls: Vec<(usize, usize)> = Vec::new();
        for (index, body) in source.rigid_bodies.iter().enumerate() {
            match (bone_of(body), body.physics) {
                (Some(at), PmxPhysics::Static) => walls.push((at, index)),
                (Some(at), _) => {
                    falling.entry(at).or_insert(index);
                }
                (None, _) => {}
            }
        }
        let mut angles: FxHashMap<usize, f32> = FxHashMap::default();
        for joint in &source.joints {
            if let (Some(_), Some(second)) = joint.bodies {
                let limits = &joint.rotation_limits;
                let widest = limits.lower.abs().max(limits.upper.abs());
                let angle = widest.x.max(widest.z).clamp(NARROWEST, WIDEST);
                angles.entry(second).or_insert(angle);
            }
        }
        let chains = self.chains(source, &falling, &angles);
        if chains.is_empty() {
            return;
        }
        let met: FxHashSet<usize> = chains
            .iter()
            .flat_map(|chain| &chain.bones)
            .flat_map(|bone| {
                let body = &source.rigid_bodies[falling[bone]];
                walls.iter().filter_map(move |&(_, wall)| {
                    let wall_body = &source.rigid_bodies[wall];
                    let meets = body.collision_mask & (1 << wall_body.group) != 0
                        && wall_body.collision_mask & (1 << body.group) != 0;
                    meets.then_some(wall)
                })
            })
            .collect();
        walls.retain(|(at, wall)| met.contains(wall) && self.bones.human(*at).is_some());
        let colliders: Vec<ElementRef> = walls
            .into_iter()
            .map(|(at, wall)| self.wall(at, &source.rigid_bodies[wall]))
            .collect();
        let mut alike: BTreeMap<(Option<usize>, Option<PartRef>, usize), Vec<Chain>> =
            BTreeMap::new();
        for chain in chains {
            let root = chain.bones[0];
            let kind = self.kind_of(&chain);
            let place = (self.bones.parent(root), self.part_for(root), kind as usize);
            alike.entry(place).or_default().push(chain);
        }
        for ((_, _, kind), chains) in alike {
            self.add_chains(SwingKind::ALL[kind], chains, &colliders);
        }
    }

    fn chains(
        &self,
        source: &Pmx,
        falling: &BTreeMap<usize, usize>,
        angles: &FxHashMap<usize, f32>,
    ) -> Vec<Chain> {
        let mut below: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut waiting = Vec::new();
        for &at in falling.keys() {
            match self.bones.parent(at).filter(|up| falling.contains_key(up)) {
                Some(parent) => below.entry(parent).or_default().push(at),
                None => waiting.push((at, false)),
            }
        }
        waiting.reverse();
        let mut chains = Vec::new();
        while let Some((root, hangs_on_another)) = waiting.pop() {
            let mut bones = vec![root];
            while let Some([next, others @ ..]) =
                below.get(&bones[bones.len() - 1]).map(Vec::as_slice)
            {
                if self.is_flesh(root) && !others.is_empty() {
                    waiting.extend([next].into_iter().chain(others).map(|&at| (at, true)));
                    break;
                }
                bones.push(*next);
                waiting.extend(others.iter().map(|&at| (at, true)));
            }
            let last = bones[bones.len() - 1];
            let body = &source.rigid_bodies[falling[&last]];
            let head = self.bones.position(last);
            let reach = (body.position - head) * 2.0;
            let tail = match reach.length() > SHORTEST {
                true => reach,
                false => Vec3::NEG_Y * thickness(body).max(SHORTEST),
            };
            let along = bones.windows(2).map(|pair| {
                self.bones
                    .position(pair[0])
                    .distance(self.bones.position(pair[1]))
            });
            chains.push(Chain {
                length: along.sum::<f32>() + tail.length(),
                tail: self.bones.rest(last).inverse().transform_vector3(tail),
                radii: bones
                    .iter()
                    .map(|bone| thickness(&source.rigid_bodies[falling[bone]]))
                    .map(|radius| radius.clamp(0.0, Swing::MOST_RADIUS))
                    .collect(),
                angles: bones
                    .iter()
                    .map(|bone| angles.get(&falling[bone]).copied().unwrap_or(WIDEST))
                    .collect(),
                bones,
                hangs_on_another,
            });
        }
        chains
    }

    fn is_flesh(&self, bone: usize) -> bool {
        self.flesh.contains(&self.bones.nodes[bone])
    }

    fn kind_of(&self, chain: &Chain) -> SwingKind {
        let root = chain.bones[0];
        let slot = self
            .part_for(root)
            .and_then(|place| self.parts.get(&place))
            .map(|part| part.definition.slot);
        let mut above = std::iter::successors(Some(root), |&at| self.bones.parent(at));
        let held = above.find_map(|at| self.bones.human(at));
        if self.is_flesh(root) {
            return SwingKind::Flesh;
        }
        match (slot, held) {
            (_, Some(HumanBone::Head)) if chain.length < LONG_HAIR => SwingKind::ShortHair,
            (_, Some(HumanBone::Head)) => SwingKind::LongHair,
            (Some(PartSlot::Body), _) if chain.bones.len() <= 2 && !chain.hangs_on_another => {
                SwingKind::Flesh
            }
            (Some(PartSlot::Bottom), _) => SwingKind::Skirt,
            _ => SwingKind::Ribbon,
        }
    }

    fn wall(&mut self, at: usize, body: &PmxRigidBody) -> ElementRef {
        let into = self.bones.rest(at).inverse();
        let shape = match shape_of(body) {
            ColliderShape::Sphere { center, radius } => ColliderShape::Sphere {
                center: into.transform_point3(center),
                radius,
            },
            ColliderShape::Capsule { start, end, radius } => ColliderShape::Capsule {
                start: into.transform_point3(start),
                end: into.transform_point3(end),
                radius,
            },
            ColliderShape::Plane { center, normal } => ColliderShape::Plane {
                center: into.transform_point3(center),
                normal: into.transform_vector3(normal),
            },
        };
        let key = self.bones.key(at).clone();
        let bone = match self.bones.owners[at] {
            Some(_) => ElementRef::local(key.clone()),
            None => ElementRef::body(key.clone()),
        };
        let collider = Collider {
            name: body.name.clone(),
            ..Collider::new(key, bone, shape)
        };
        self.add_collider(at, collider)
    }

    fn add_chains(&mut self, kind: SwingKind, chains: Vec<Chain>, colliders: &[ElementRef]) {
        for chain in &chains {
            self.end_bone(chain.bones[chain.bones.len() - 1], chain.tail);
        }
        let Some(longest) = chains.iter().max_by_key(|chain| chain.bones.len()) else {
            return;
        };
        let root = longest.bones[0];
        let swing = Swing {
            name: self.model.node(self.bones.nodes[root]).name.clone(),
            radius: Profile::through(&longest.radii),
            limit: Some(SwingLimit {
                range: rikka_rk3d::SwingRange::Cone {
                    angle: Profile::through(&longest.angles),
                },
                rotation: glam::Quat::IDENTITY,
            }),
            colliders: match kind {
                SwingKind::Flesh => Vec::new(),
                _ => colliders.to_vec(),
            },
            ..Swing::new(
                KeyMaker::new().make(self.bones.key(root).as_str(), "swing"),
                Vec::new(),
                kind.feel(),
            )
        };
        let strands = chains.into_iter().map(|chain| chain.bones).collect();
        self.add_swing(strands, &swing);
    }
}
