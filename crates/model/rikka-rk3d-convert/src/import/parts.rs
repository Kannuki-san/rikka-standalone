use std::collections::{BTreeMap, BTreeSet};

use rikka_mmd::{Pmx, PmxPhysics};
use rikka_model_core::{MaterialId, NodeId, PartSlot};
use rikka_rk3d::{
    Bone, ElementRef, Key, KeyMaker, Lineage, ModelKind, Owner, Part, PartDefinition, PartMaterial,
    PartRef, Scope, Weights,
};
use rustc_hash::FxHashMap;

use super::geometry::{MorphPlace, Placing, Whole};
use super::patches::Patch;
use super::{Reading, first_outfit};

pub(super) fn layer(slot: PartSlot) -> i32 {
    match slot {
        PartSlot::Body | PartSlot::Face => 0,
        PartSlot::InnerTop | PartSlot::InnerBottom | PartSlot::Legwear => 10,
        PartSlot::Top | PartSlot::Bottom | PartSlot::Gloves | PartSlot::Other => 20,
        PartSlot::Shoes => 30,
        PartSlot::Hair | PartSlot::Accessories => 40,
    }
}

impl Reading<'_> {
    pub(super) fn read_parts(&mut self) {
        let world = self.model.world_transforms();
        let patches = std::mem::take(&mut self.patches);
        let mut keys: BTreeMap<Owner, KeyMaker> = BTreeMap::new();
        for index in 0..self.model.nodes.len() {
            let node = NodeId(index as u32);
            if self.model.node(node).mesh.is_none() {
                continue;
            }
            let lineage = Lineage::derived(self.seed.clone().field(&(index as u32).to_le_bytes()));
            let placing = Placing {
                model: self.model,
                bones: &self.bones,
                world: &world,
            };
            let Some(whole) = placing.read(node, lineage) else {
                continue;
            };
            let count = patches.of(node).len();
            for (slot, group) in patches.groups(node) {
                let is_split = group.len() < count;
                self.read_part(node, &whole, slot, &group, is_split, &mut keys);
            }
        }
        self.hand_out_bones();
    }

    fn read_part(
        &mut self,
        node: NodeId,
        whole: &Whole,
        slot: PartSlot,
        patches: &[&Patch],
        is_split: bool,
        keys: &mut BTreeMap<Owner, KeyMaker>,
    ) {
        let patch_of = |id: u32| -> Option<&Patch> {
            let face = whole.mesh.face_index(id)?;
            let submesh = whole.mesh.face_materials.get(face).copied().unwrap_or(0);
            let vertex = whole.corner_vertices[whole.mesh.face_corners(face).start];
            let mut patches = patches.iter().copied();
            patches.find(|patch| patch.has(submesh.into(), vertex))
        };
        let mut mesh = whole.mesh.with_faces(|id| patch_of(id).is_some());
        if mesh.face_count() == 0 {
            return;
        }
        if is_split {
            mesh.lineage = Lineage::derived(
                self.seed
                    .clone()
                    .field(&node.0.to_le_bytes())
                    .field(slot.id().as_bytes()),
            );
        }
        let mut held: Vec<Option<MaterialId>> = Vec::new();
        for patch in patches {
            if !held.contains(&patch.material) {
                held.push(patch.material);
            }
        }
        let slots: Vec<u16> = mesh
            .faces
            .iter()
            .map(|&id| {
                let material = patch_of(id).and_then(|patch| patch.material);
                held.iter().position(|held| *held == material).unwrap_or(0) as u16
            })
            .collect();
        mesh.face_materials = match slots.iter().any(|&slot| slot != 0) {
            true => slots.into(),
            false => Vec::new().into(),
        };
        let mut mesh = mesh.without_unused();
        let garment = self.cloth.garment(node, slot, whole, &mut mesh);

        let owner = match self.kind == ModelKind::Character && slot.is_garment() {
            true => Owner::Outfit(first_outfit()),
            false => Owner::Body,
        };
        let own_name = self.model.node(node).name.clone();
        let name = match (is_split, &held[..]) {
            (false, _) => own_name,
            (true, [Some(only)]) => self.model.material(*only).name.clone(),
            (true, _) => slot.id().to_owned(),
        };
        let keys = keys.entry(owner.clone()).or_default();
        let key = keys.make(if is_split { slot.id() } else { &name }, slot.id());
        let place = PartRef::new(owner, key);
        let mut definition = PartDefinition::new(name, slot);
        definition.layer = layer(slot);
        definition.garment = garment;
        definition.materials = self.part_materials(&held);
        if mesh.weights.is_none() {
            definition.attach = self
                .bones
                .holder(self.model, node)
                .map(|at| self.bones.place(at));
        }
        let mut part = Part::new(definition, mesh);
        let weights = &self.model.node(node).morph_weights;
        let targets: FxHashMap<&Key, u32> = whole.morphs.iter().zip(0..).collect();
        for (index, morph) in part.mesh.morphs.iter_mut().enumerate() {
            let Some(&target) = targets.get(&morph.key) else {
                continue;
            };
            let value = weights.get(target as usize).copied().unwrap_or(0.0);
            if value.is_finite() {
                morph.default = value;
                morph.min = value.min(0.0);
                morph.max = value.max(1.0);
            }
            self.morphs
                .entry((node, target))
                .or_default()
                .push(MorphPlace {
                    part: place.clone(),
                    morph: morph.key.clone(),
                    index,
                });
        }
        self.nodes.entry(node).or_default().push(place.clone());
        self.parts.insert(place, part);
    }

    fn part_materials(&self, held: &[Option<MaterialId>]) -> Vec<PartMaterial> {
        let mut keys = KeyMaker::new();
        let is_ordered = self.model.extensions.get::<Pmx>().is_some();
        held.iter()
            .enumerate()
            .map(|(index, material)| {
                let name = material
                    .map(|material| self.model.material(material).name.clone())
                    .unwrap_or_default();
                PartMaterial {
                    key: keys.make(&name, &format!("slot-{}", index + 1)),
                    material: pending(*material),
                    order: material
                        .filter(|_| is_ordered)
                        .map_or(0, |material| material.0 as i32),
                }
            })
            .collect()
    }

    fn hand_out_bones(&mut self) {
        let mut users: Vec<BTreeSet<PartRef>> = vec![BTreeSet::new(); self.bones.len()];
        let known: FxHashMap<&Key, usize> = (0..self.bones.len())
            .map(|at| (self.bones.key(at), at))
            .collect();
        let mut pulls = BTreeMap::new();
        for (place, part) in &self.parts {
            if let Some(weights) = &part.mesh.weights {
                let joints: Vec<Option<usize>> = weights
                    .joints
                    .iter()
                    .map(|joint| known.get(&joint.key).copied())
                    .collect();
                for &at in joints.iter().flatten() {
                    users[at].insert(place.clone());
                }
                pulls.insert(place.clone(), self.pull(weights, &joints));
            }
            if let Some(attach) = &part.definition.attach
                && let Some(&at) = known.get(&attach.key)
            {
                users[at].insert(place.clone());
            }
        }
        self.pulls = pulls;
        let mut together: Vec<Vec<usize>> = Vec::new();
        if let Some(vrm) = self.model.extensions.get::<rikka_vrm::Vrm>() {
            together.extend(vrm.spring_bone.springs.iter().map(|spring| {
                spring
                    .joints
                    .iter()
                    .filter_map(|joint| self.bones.index(joint.node))
                    .collect()
            }));
            together.extend(vrm.constraints.iter().map(|constraint| {
                [constraint.node, constraint.constraint.source()]
                    .into_iter()
                    .filter_map(|node| self.bones.index(node))
                    .collect::<Vec<_>>()
            }));
        }
        if let Some(pmx) = self.model.extensions.get::<Pmx>() {
            let node = |bone: usize| {
                pmx.bones
                    .get(bone)
                    .and_then(|bone| self.bones.index(bone.node))
            };
            let falling: BTreeSet<usize> = pmx
                .rigid_bodies
                .iter()
                .filter(|body| body.physics != PmxPhysics::Static)
                .filter_map(|body| node(body.bone?))
                .collect();
            for &at in &falling {
                let above = self.bones.parent(at);
                together.extend(
                    above
                        .filter(|above| falling.contains(above))
                        .map(|above| vec![above, at]),
                );
            }
            for (at, bone) in pmx.bones.iter().enumerate() {
                if let Some(ik) = &bone.ik {
                    let links = ik.links.iter().map(|link| link.bone);
                    let group = links.chain([at, ik.target]).filter_map(node).collect();
                    together.push(group);
                }
                if let Some(append) = &bone.append {
                    together.push([at, append.parent].into_iter().filter_map(node).collect());
                }
            }
        }
        if let Some(unity) = self.model.extensions.get::<rikka_unity::UnityAvatar>() {
            together.extend(unity.groups().map(|group| {
                group
                    .into_iter()
                    .filter_map(|node| self.bones.index(node))
                    .collect()
            }));
        }
        let parts = &self.parts;
        let is_character = self.kind == ModelKind::Character;
        self.bones.hand_out(
            &users,
            |place| {
                let slot = parts.get(place).map(|part| part.definition.slot);
                is_character && slot.is_some_and(|slot| slot.is_garment() || slot == PartSlot::Hair)
            },
            &together,
        );
    }

    pub(super) fn read_skeleton(&mut self) {
        let mut held: BTreeMap<Option<PartRef>, Vec<Bone>> = BTreeMap::new();
        for at in 0..self.bones.len() {
            let bone = self.bones.bone(self.model, at);
            held.entry(self.bones.owners[at].clone())
                .or_default()
                .push(bone);
        }
        let places: FxHashMap<Key, ElementRef> = (0..self.bones.len())
            .map(|at| (self.bones.key(at).clone(), self.bones.place(at)))
            .collect();
        for (place, part) in &mut self.parts {
            let home = Scope::Part(place.clone());
            let seen = |bone: &ElementRef| match places.get(&bone.key) {
                Some(held) if held.scope == home => ElementRef::local(bone.key.clone()),
                Some(held) => held.clone(),
                None => bone.clone(),
            };
            if let Some(weights) = &mut part.mesh.weights {
                for joint in &mut weights.joints {
                    *joint = seen(joint);
                }
            }
            if let Some(attach) = &mut part.definition.attach {
                *attach = seen(attach);
            }
            if let Some(bones) = held.remove(&Some(place.clone())) {
                part.definition.bones = bones;
            }
        }
        self.document.body.skeleton.bones = held.remove(&None).unwrap_or_default();
    }

    pub(super) fn seen(&self, at: usize, home: &Scope) -> ElementRef {
        let place = self.bones.place(at);
        match place.scope == *home {
            true => ElementRef::local(place.key),
            false => place,
        }
    }

    pub(super) fn part_for(&self, at: usize) -> Option<PartRef> {
        if let Some(owner) = &self.bones.owners[at] {
            return Some(owner.clone());
        }
        self.pulls
            .iter()
            .map(|(place, pull)| (place, pull[at]))
            .filter(|(_, pull)| *pull > 0.0)
            .max_by(|(_, one), (_, other)| one.total_cmp(other))
            .map(|(place, _)| place.clone())
            .or_else(|| self.main_part())
    }

    fn pull(&self, weights: &Weights, joints: &[Option<usize>]) -> Vec<f32> {
        let mut pull = vec![0.0; self.bones.len()];
        for (&joint, weight) in weights.bones.iter().zip(weights.values.iter()) {
            if let Some(at) = joints[joint as usize] {
                pull[at] += weight;
            }
        }
        for at in (0..pull.len()).rev() {
            if let Some(parent) = self.bones.parent(at) {
                pull[parent] += pull[at];
            }
        }
        pull
    }
}

const PENDING: &str = "pending";

pub(super) fn pending(material: Option<MaterialId>) -> ElementRef {
    let number = material.map_or(0, |material| material.0 + 1);
    let key = Key::new(format!("{PENDING}-{number}")).expect("the name is a key");
    ElementRef::local(key)
}

pub(super) fn pending_material(place: &ElementRef) -> Option<MaterialId> {
    let number: u32 = place
        .key
        .as_str()
        .strip_prefix(PENDING)?
        .strip_prefix('-')?
        .parse()
        .ok()?;
    number.checked_sub(1).map(MaterialId)
}
