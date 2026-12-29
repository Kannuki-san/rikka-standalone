use std::collections::{BTreeMap, BTreeSet};

use ade_model_figure::{Bones, turned};
use glam::{Affine3A, EulerRot, Quat, Vec3};
use rikka_humanoid::Anatomy;
use rikka_mesh_build::resampled;
use rikka_model_core::{Bounds, HumanBone};
use rikka_physics_bones::body_colliders;
use rikka_polymesh::Influence;
use rikka_rk3d::{
    Bone, Collider, ColliderShape, Document, ElementRef, Key, KeyMaker, Owner, PartRef, Pose,
    Profile, Scope, Swing, SwingKind, SwingLimit, SwingRange, Weave,
};
use rikka_rk3d_convert::{Purpose, to_model};
use rikka_spatial::{Culling, Ray, TriangleBvh, closest_point_on_segment};
use serde::Deserialize;

use crate::Told;
use crate::bench::{Bench, listed};
use crate::fit::home;
use crate::step::Act;
use crate::value::{Along, words};
use crate::weights::{self, Hold, group, settle};
use crate::wheres::Where;

const COLLIDER_REACH: f32 = 0.3;

fn relative(parent: Option<Affine3A>, at: Vec3) -> (Vec3, Quat) {
    let parent = parent.unwrap_or(Affine3A::IDENTITY);
    let (_, turn, _) = parent.to_scale_rotation_translation();
    (
        parent.inverse().transform_point3(at),
        turn.inverse().normalize(),
    )
}

fn bone_mut<'a>(bench: &'a mut Bench, bone: &ElementRef) -> Told<&'a mut Bone> {
    let bones = match &bone.scope {
        Scope::Part(place) => &mut bench.definition(place)?.bones,
        _ => &mut bench.document.body.skeleton.bones,
    };
    bones
        .iter_mut()
        .find(|held| held.key == bone.key)
        .ok_or_else(|| format!("there is no bone {bone}"))
}

/// Puts bones back to where they were after something above them moved.
fn settle_children(bench: &mut Bench, before: &Bones, moved: &ElementRef) -> Told<()> {
    let children: Vec<ElementRef> = before.children(moved).into_iter().cloned().collect();
    for child in children {
        let after = bench.bones();
        let (Some(spot), Some(own)) = (before.get(&child), after.get(&child)) else {
            continue;
        };
        let above = own.parent.as_ref().and_then(|parent| after.get(parent));
        let above = above.map_or(Affine3A::IDENTITY, |above| above.world);
        let (_, rotation, translation) =
            (above.inverse() * spot.world).to_scale_rotation_translation();
        let held = bone_mut(bench, &child)?;
        (held.rotation, held.translation) = (rotation.normalize(), translation);
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetBone {
    bone: Key,
    part: Option<PartRef>,
    name: Option<String>,
    parent: Option<String>,
    at: Option<Vec3>,
    tail: Option<Vec3>,
    human: Option<HumanBone>,
}

impl Act for SetBone {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let reference = match &self.part {
            Some(part) => {
                bench.part(part)?;
                part.element(self.bone.clone())
            }
            None => ElementRef::body(self.bone.clone()),
        };
        let before = bench.bones();
        let known = before.get(&reference).cloned();
        let parent = match &self.parent {
            Some(parent) => Some(bench.bone(parent, self.part.as_ref())?),
            None => known.as_ref().and_then(|spot| spot.parent.clone()),
        };
        let above = parent.as_ref().and_then(|parent| before.get(parent));
        let above = above.map(|spot| spot.world);
        let at = self.at.or(known.as_ref().map(|spot| spot.head()));
        let at = at.ok_or_else(|| format!("{reference} is new; give `at`"))?;
        let (translation, rotation) = relative(above, at);
        if known.is_none() {
            let bone = Bone {
                translation,
                rotation,
                ..Bone::new(self.bone.clone(), self.bone.as_str(), parent.clone())
            };
            match &self.part {
                Some(part) => bench.definition(part)?.bones.push(bone),
                None => bench.document.body.skeleton.bones.push(bone),
            }
        } else {
            let turn = known.as_ref().map(|spot| spot.world);
            let turn = turn.map(|world| world.to_scale_rotation_translation().1);
            let held = bone_mut(bench, &reference)?;
            held.parent = parent;
            held.translation = translation;
            held.rotation = (rotation * turn.unwrap_or_default()).normalize();
        }
        let world = bench
            .bones()
            .get(&reference)
            .map(|spot| spot.world)
            .ok_or_else(|| format!("{reference} would hang on itself"))?;
        let held = bone_mut(bench, &reference)?;
        if let Some(name) = &self.name {
            held.name.clone_from(name);
        }
        if let Some(tail) = self.tail {
            held.tail = Some(world.inverse().transform_point3(tail));
        }
        held.human = self.human.or(held.human);
        settle_children(bench, &before, &reference)
    }
}

/// Adds a row of bones along a path to a part, and answers their names from the root outwards.
pub(crate) fn make_chain(
    bench: &mut Bench,
    place: &PartRef,
    stem: &str,
    root: &str,
    path: &[Vec3],
    count: usize,
) -> Told<Vec<ElementRef>> {
    if !(1..=32).contains(&count) {
        return Err("give 1 to 32 `bones`".to_owned());
    }
    let root = bench.bone(root, Some(place))?;
    let spots = resampled(path, count + 1, false).map_err(words)?;
    let above = bench.bones().get(&root).map(|spot| spot.world);
    let definition = bench.definition(place)?;
    let mut keys = KeyMaker::with_taken(definition.bones.iter().map(|bone| &bone.key));
    let mut parent = root;
    let mut chain = Vec::new();
    for index in 0..count {
        let key = keys.make(&format!("{stem}-{}", index + 1), "bone");
        let (translation, rotation) = match index {
            0 => relative(above, spots[0]),
            _ => (spots[index] - spots[index - 1], Quat::IDENTITY),
        };
        let reference = place.element(key.clone());
        definition.bones.push(Bone {
            translation,
            rotation,
            tail: Some(spots[index + 1] - spots[index]),
            ..Bone::new(key.clone(), key.as_str(), Some(parent))
        });
        parent = reference.clone();
        chain.push(reference);
    }
    Ok(chain)
}

/// The line a chain runs along, its last end included.
pub(crate) fn chain_line(bones: &Bones, chain: &[ElementRef]) -> Vec<Vec3> {
    let heads = chain
        .iter()
        .filter_map(|bone| bones.get(bone).map(|spot| spot.head()));
    let end = chain
        .last()
        .and_then(|last| bones.reach(last))
        .map(|[_, end]| end);
    heads.chain(end).collect()
}

fn along_line(line: &[Vec3], point: Vec3) -> (f32, f32) {
    let mut best = (0.0, f32::INFINITY);
    for (index, pair) in line.windows(2).enumerate() {
        let near = closest_point_on_segment(point, pair[0], pair[1]);
        let distance = near.point.distance(point);
        if distance < best.1 {
            best = (index as f32 + near.parameter, distance);
        }
    }
    best
}

/// Shares a point between the bones of a chain by where along it the point lies.
pub(crate) fn along_chain(
    chain: &[ElementRef],
    line: &[Vec3],
    point: Vec3,
) -> Vec<(ElementRef, f32)> {
    let (at, _) = along_line(line, point);
    shared(chain, None, at)
}

fn shared(chain: &[ElementRef], root: Option<&ElementRef>, at: f32) -> Vec<(ElementRef, f32)> {
    let at = at.max(0.0) - 1.0;
    let index = at.floor();
    let share = at - index;
    let bone = |index: f32| match index < 0.0 {
        true => root.unwrap_or(&chain[0]),
        false => &chain[(index as usize).min(chain.len() - 1)],
    };
    let (first, second) = (bone(index), bone(index + 1.0));
    match first == second {
        true => vec![(first.clone(), 1.0)],
        false => vec![(first.clone(), 1.0 - share), (second.clone(), share)],
    }
}

/// How far bones may turn, in degrees: a cone, or a limit by its name. Without `turn` it opens where
/// the limit before it did.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Opening {
    Cone(Along),
    Named {
        cone: Option<Along>,
        hinge: Option<Along>,
        pitch: Option<Along>,
        yaw: Option<Along>,
        turn: Option<Vec3>,
    },
}

const UNLIMITED: f32 = 180.0;

impl Opening {
    fn limit(&self, before: Option<&SwingLimit>) -> Told<Option<SwingLimit>> {
        let radians = |angle: &Along| {
            let mut angle = angle.profile();
            angle.value = angle.value.to_radians();
            angle
        };
        let (range, turn) = match self {
            Opening::Cone(angle)
            | Opening::Named {
                cone: Some(angle), ..
            } if angle.profile().value >= UNLIMITED => return Ok(None),
            Opening::Cone(angle) => (
                SwingRange::Cone {
                    angle: radians(angle),
                },
                None,
            ),
            Opening::Named {
                cone, hinge, turn, ..
            } if cone.is_some() || hinge.is_some() => match (cone, hinge) {
                (Some(angle), _) => (
                    SwingRange::Cone {
                        angle: radians(angle),
                    },
                    *turn,
                ),
                (None, Some(angle)) => (
                    SwingRange::Hinge {
                        angle: radians(angle),
                    },
                    *turn,
                ),
                (None, None) => return Ok(None),
            },
            Opening::Named {
                pitch: Some(pitch),
                yaw: Some(yaw),
                turn,
                ..
            } => (
                SwingRange::Spherical {
                    pitch: radians(pitch),
                    yaw: radians(yaw),
                },
                *turn,
            ),
            Opening::Named { .. } => {
                return Err("give `limit` as degrees, {hinge}, or {pitch, yaw}".to_owned());
            }
        };
        let rotation = match (turn, before) {
            (Some(turn), _) => {
                let [x, y, z] = turn.to_array().map(f32::to_radians);
                Quat::from_euler(EulerRot::YXZ, y, x, z)
            }
            (None, Some(before)) => before.rotation,
            (None, None) => Quat::IDENTITY,
        };
        Ok(Some(SwingLimit { range, rotation }))
    }
}

/// How strands swing. What is absent stays as it is, or as usual.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SwingValues {
    like: Option<SwingKind>,
    hertz: Option<Along>,
    damping: Option<Along>,
    mass: Option<Along>,
    gravity: Option<Along>,
    support: Option<Along>,
    carried: Option<Along>,
    air: Option<Along>,
    wind: Option<Along>,
    stretch: Option<Along>,
    squish: Option<Along>,
    radius: Option<Along>,
    weave: Option<Weave>,
    limit: Option<Opening>,
    colliders: Option<Vec<Key>>,
    meets: Option<bool>,
}

/// The colliders of the body that any of the strands comes near.
fn near_colliders(bench: &Bench, bones: &Bones, strands: &[Vec<ElementRef>]) -> Vec<ElementRef> {
    let lines: Vec<Vec<Vec3>> = strands
        .iter()
        .map(|strand| chain_line(bones, strand))
        .collect();
    let skeleton = &bench.document.body.skeleton;
    let body = Scope::Owner(Owner::Body);
    skeleton
        .colliders
        .iter()
        .filter(|collider| {
            let Some(spot) = bones.get(&collider.bone.resolved(&body)) else {
                return false;
            };
            let middle = match collider.shape {
                ColliderShape::Sphere { center, .. } | ColliderShape::Plane { center, .. } => {
                    center
                }
                ColliderShape::Capsule { start, end, .. } => (start + end) * 0.5,
            };
            let middle = spot.world.transform_point3(middle);
            let mut lines = lines.iter();
            lines.any(|line| along_line(line, middle).1 < COLLIDER_REACH)
        })
        .map(|collider| ElementRef::body(collider.key.clone()))
        .collect()
}

impl SwingValues {
    fn set(&self, bench: &Bench, swing: &mut Swing) -> Told<()> {
        if let Some(kind) = self.like {
            swing.feel = kind.feel();
            swing.limit = kind.limit();
        }
        let feel = &mut swing.feel;
        let values: [(&Option<Along>, &mut Profile); 11] = [
            (&self.hertz, &mut feel.hertz),
            (&self.damping, &mut feel.damping),
            (&self.mass, &mut feel.mass),
            (&self.gravity, &mut feel.gravity),
            (&self.support, &mut feel.support),
            (&self.carried, &mut feel.carried),
            (&self.air, &mut feel.air),
            (&self.wind, &mut feel.wind),
            (&self.stretch, &mut feel.stretch),
            (&self.squish, &mut feel.squish),
            (&self.radius, &mut swing.radius),
        ];
        for (value, held) in values {
            if let Some(value) = value {
                *held = value.profile();
            }
        }
        if let Some(opening) = &self.limit {
            swing.limit = opening.limit(swing.limit.as_ref())?;
        }
        swing.weave = self.weave.unwrap_or(swing.weave);
        swing.meets_swings = self.meets.unwrap_or(swing.meets_swings);
        if let Some(colliders) = &self.colliders {
            let known = &bench.document.body.skeleton.colliders;
            if let Some(missing) = colliders
                .iter()
                .find(|key| !known.iter().any(|collider| collider.key == **key))
            {
                return Err(format!(
                    "there is no collider \"{missing}\"; the body has {}",
                    listed(known.iter().map(|collider| &collider.key))
                ));
            }
            swing.colliders = colliders.iter().cloned().map(ElementRef::body).collect();
        }
        Ok(())
    }
}

/// Lets strands of bones swing together.
pub(crate) fn make_swing(
    bench: &mut Bench,
    place: &PartRef,
    stem: &str,
    strands: Vec<Vec<ElementRef>>,
    usual: SwingKind,
    values: &SwingValues,
) -> Told<()> {
    let colliders = near_colliders(bench, &bench.bones(), &strands);
    let definition = &bench.part(place)?.definition;
    let mut keys = KeyMaker::with_taken(definition.swings.iter().map(|swing| &swing.key));
    let home = Scope::Part(place.clone());
    let near = |bone: ElementRef| match bone.scope == home {
        true => ElementRef::local(bone.key),
        false => bone,
    };
    let strands = strands
        .into_iter()
        .map(|strand| strand.into_iter().map(near).collect())
        .collect();
    let kind = values.like.unwrap_or(usual);
    let mut swing = Swing {
        limit: kind.limit(),
        colliders,
        ..Swing::new(keys.make(stem, "swing"), strands, kind.feel())
    };
    values.set(bench, &mut swing)?;
    bench.definition(place)?.swings.push(swing);
    Ok(())
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Chain {
    part: PartRef,
    name: Key,
    root: String,
    path: Vec<Vec3>,
    bones: usize,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    #[serde(default)]
    mirror: bool,
    #[serde(flatten)]
    swing: SwingValues,
}

impl Act for Chain {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let mut chains = Vec::new();
        let sides: &[(f32, &str)] = match self.mirror {
            true => &[(1.0, "-a"), (-1.0, "-b")],
            false => &[(1.0, "")],
        };
        for (side, suffix) in sides {
            let path: Vec<Vec3> = self
                .path
                .iter()
                .map(|point| *point * Vec3::new(*side, 1.0, 1.0))
                .collect();
            let root = match side < &0.0 {
                true => {
                    let own = bench.bone(&self.root, Some(&self.part))?;
                    let bones = bench.bones();
                    bones.partner(&own).unwrap_or(&own).to_string()
                }
                false => self.root.clone(),
            };
            let stem = format!("{}{suffix}", self.name);
            let chain = make_chain(bench, &self.part, &stem, &root, &path, self.bones)?;
            let line = chain_line(&bench.bones(), &chain);
            chains.push((chain, line));
        }
        let strands = chains.iter().map(|(chain, _)| chain.clone()).collect();
        let is_hair = bench.bone(&self.root, Some(&self.part))?.key.as_str() == "head";
        let usual = match is_hair {
            true => SwingKind::LongHair,
            false => SwingKind::Ribbon,
        };
        make_swing(
            bench,
            &self.part,
            self.name.as_str(),
            strands,
            usual,
            &self.swing,
        )?;
        bench.rework(&self.part, self.wanted.as_ref(), |mesh, chosen| {
            let positions = mesh.positions.clone();
            weights::set_rows(mesh, &self.part, &chosen.points, |point| {
                let at = positions[point];
                chains
                    .iter()
                    .min_by(|a, b| along_line(&a.1, at).1.total_cmp(&along_line(&b.1, at).1))
                    .map(|(chain, line)| along_chain(chain, line, at))
            });
            Ok(())
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Hang {
    part: PartRef,
    name: Option<Key>,
    #[serde(default = "hips")]
    root: String,
    #[serde(default = "eight")]
    chains: usize,
    #[serde(default = "three")]
    bones: usize,
    top: Option<f32>,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    #[serde(flatten)]
    swing: SwingValues,
}

fn hips() -> String {
    "hips".to_owned()
}

fn eight() -> usize {
    8
}

fn three() -> usize {
    3
}

impl Act for Hang {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        if !(3..=48).contains(&self.chains) || !(1..=16).contains(&self.bones) {
            return Err("give 3 to 48 `chains` of 1 to 16 `bones`".to_owned());
        }
        let mesh = bench.poly(&self.part)?;
        let chosen = bench.chosen(&self.part, &mesh, self.wanted.as_ref())?;
        let points: Vec<Vec3> = chosen
            .point_list()
            .into_iter()
            .map(|point| mesh.positions[point as usize])
            .collect();
        let bounds = Bounds::from_points(points.iter().copied());
        if bounds.is_empty() {
            return Err("the part is empty".to_owned());
        }
        let (low, high) = (bounds.min, bounds.max);
        let top = self.top.unwrap_or(high.y - (high.y - low.y) * 0.1);
        let height = top - low.y;
        if height < 1e-3 {
            return Err("nothing hangs below `top`".to_owned());
        }
        let near: Vec<Vec3> = points
            .iter()
            .copied()
            .filter(|point| (point.y - top).abs() < height * 0.2)
            .collect();
        let middle = near.iter().sum::<Vec3>() / near.len().max(1) as f32;
        let triangles = mesh.triangulate().points(&mesh);
        let tree = TriangleBvh::new(mesh.positions.clone(), triangles).map_err(words)?;
        let direction = |chain: usize| {
            let angle = std::f32::consts::TAU * chain as f32 / self.chains as f32;
            Vec3::new(angle.sin(), 0.0, angle.cos())
        };
        let stem = self.name.as_ref().unwrap_or(&self.part.part).clone();
        let mut chains: Vec<Vec<ElementRef>> = Vec::new();
        for chain in 0..self.chains {
            let out = direction(chain);
            let mut path = Vec::new();
            let mut radius = 0.0;
            for level in 0..=self.bones {
                let share = level as f32 / self.bones as f32;
                let y = top - height * (share * 0.98 + 0.005);
                let from = Vec3::new(middle.x, y, middle.z);
                let hit =
                    Ray::new(from, out).and_then(|ray| tree.ray_cast(&ray, 10.0, Culling::None));
                radius = hit.map_or(radius, |hit| hit.distance);
                path.push(from + out * radius);
            }
            let stem = format!("{stem}-{}", chain + 1);
            let made = make_chain(bench, &self.part, &stem, &self.root, &path, self.bones)?;
            chains.push(made);
        }
        let swing = SwingValues {
            weave: self.swing.weave.or(Some(Weave::Loop)),
            ..self.swing.clone()
        };
        let strands = chains.clone();
        let usual = SwingKind::Skirt;
        make_swing(bench, &self.part, stem.as_str(), strands, usual, &swing)?;
        let root = bench.bone(&self.root, Some(&self.part))?;
        bench.rework(&self.part, self.wanted.as_ref(), |mesh, chosen| {
            let positions = mesh.positions.clone();
            weights::set_rows(mesh, &self.part, &chosen.points, |point| {
                let at = positions[point];
                let along = (top - at.y) / height * self.bones as f32;
                let angle = (at.x - middle.x).atan2(at.z - middle.z) / std::f32::consts::TAU;
                let around = angle.rem_euclid(1.0) * self.chains as f32;
                let first = around.floor() as usize % self.chains;
                let share = around.fract();
                let mut row: Vec<(ElementRef, f32)> = Vec::new();
                for (chain, weight) in [(first, 1.0 - share), ((first + 1) % self.chains, share)] {
                    for (bone, own) in shared(&chains[chain], Some(&root), along) {
                        match row.iter_mut().find(|(known, _)| *known == bone) {
                            Some((_, known)) => *known += own * weight,
                            None => row.push((bone, own * weight)),
                        }
                    }
                }
                Some(row)
            });
            Ok(())
        })?;
        bench.note(format!(
            "{} hangs on {} chains of {} bones from {:.2} m down",
            self.part, self.chains, self.bones, top
        ));
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Bind {
    part: PartRef,
    to: Hold,
    #[serde(rename = "where")]
    wanted: Option<Where>,
}

impl Act for Bind {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let before = bench.poly(&self.part)?;
        let chosen = bench.chosen(&self.part, &before, self.wanted.as_ref())?;
        let mut after = before.clone();
        weights::hold(
            bench,
            &self.part,
            &mut after,
            &chosen.points,
            Some(&self.to),
        )?;
        bench.put(&self.part, &before, after)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Weight {
    part: PartRef,
    bone: String,
    #[serde(rename = "where")]
    wanted: Where,
    weight: f32,
    #[serde(default)]
    radius: f32,
}

impl Act for Weight {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bone = bench.bone(&self.bone, Some(&self.part))?;
        let target = self.weight.clamp(0.0, 1.0);
        bench.rework(&self.part, Some(&self.wanted), |mesh, chosen| {
            let shares = match self.radius > 0.0 {
                true => rikka_mesh_build::falloff_weights(
                    mesh,
                    &chosen.points,
                    self.radius,
                    rikka_mesh_build::Falloff::Smooth,
                ),
                false => chosen.weights(),
            };
            let index = group(mesh, &self.part, &bone);
            let count = mesh.point_count();
            mesh.vertex_groups.ensure_weights(count);
            mesh.vertex_groups.weights.edit_rows(|point, row| {
                let share = shares[point];
                if share <= 0.0 {
                    return;
                }
                let own = row
                    .iter()
                    .find(|influence| influence.group == index)
                    .map_or(0.0, |influence| influence.weight);
                let wanted = own + (target - own) * share;
                let others: f32 = 1.0 - own;
                row.retain(|influence| influence.group != index);
                for influence in row.iter_mut() {
                    influence.weight *= match others > 1e-6 {
                        true => (1.0 - wanted) / others,
                        false => 0.0,
                    };
                }
                row.push(Influence {
                    group: index,
                    weight: wanted,
                });
                settle(row);
            });
            Ok(())
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SmoothWeights {
    part: PartRef,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    #[serde(default = "three")]
    times: usize,
    #[serde(default = "half")]
    strength: f32,
}

fn half() -> f32 {
    0.5
}

impl Act for SmoothWeights {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        bench.rework(&self.part, self.wanted.as_ref(), |mesh, chosen| {
            if !mesh.vertex_groups.has_weights() {
                return Err(format!("{} has no weights yet", self.part));
            }
            let times = self.times.min(100) as u32;
            weights::smooth(mesh, &chosen.points, times, self.strength.clamp(0.0, 1.0));
            Ok(())
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetSwing {
    part: PartRef,
    swings: Option<Vec<Key>>,
    #[serde(flatten)]
    values: SwingValues,
}

impl Act for SetSwing {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let mut swings = bench.part(&self.part)?.definition.swings.clone();
        let known = listed(swings.iter().map(|swing| &swing.key));
        let mut set = 0;
        for swing in &mut swings {
            if self
                .swings
                .as_ref()
                .is_none_or(|asked| asked.contains(&swing.key))
            {
                self.values.set(bench, swing)?;
                set += 1;
            }
        }
        if set < self.swings.as_ref().map_or(1, Vec::len) {
            return Err(format!("{} has the swings {known}", self.part));
        }
        bench.definition(&self.part)?.swings = swings;
        Ok(())
    }
}

/// Lets bones that are there already swing, with everything that hangs from them.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Sway {
    part: PartRef,
    name: Option<Key>,
    bones: Vec<String>,
    #[serde(flatten)]
    swing: SwingValues,
}

impl Act for Sway {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bones = bench.bones();
        let human = |bone: &ElementRef| {
            HumanBone::ALL
                .iter()
                .any(|human| bones.human(*human) == Some(bone))
        };
        let mut waiting = Vec::new();
        for name in self.bones.iter().rev() {
            let bone = bench.bone(name, Some(&self.part))?;
            if human(&bone) {
                return Err(format!("{bone} is moved by poses and cannot swing"));
            }
            waiting.push(bone);
        }
        let mut seen: BTreeSet<ElementRef> = BTreeSet::new();
        let mut strands: Vec<Vec<ElementRef>> = Vec::new();
        while let Some(root) = waiting.pop() {
            let mut strand = Vec::new();
            let mut next = Some(root);
            while let Some(bone) = next.filter(|bone| seen.insert(bone.clone())) {
                let children = bones.children(&bone).into_iter().cloned();
                let mut children = children.filter(|child| !human(child));
                next = children.next();
                waiting.extend(children);
                strand.push(bone);
            }
            if !strand.is_empty() {
                strands.push(strand);
            }
        }
        for strand in &strands {
            if let [only] = strand.as_slice()
                && let (Some(spot), Some([_, end])) = (bones.get(only), bones.reach(only))
            {
                let held = bone_mut(bench, only)?;
                let tail = spot.world.inverse().transform_point3(end);
                held.tail.get_or_insert(tail);
            }
        }
        let home = Scope::Part(self.part.clone());
        let mut swings = bench.part(&self.part)?.definition.swings.clone();
        for strand in swings.iter_mut().flat_map(|swing| &mut swing.strands) {
            let taken = strand
                .iter()
                .position(|bone| seen.contains(&bone.resolved(&home)));
            let Some(taken) = taken else {
                continue;
            };
            let end = strand[taken].resolved(&home);
            strand.truncate(taken);
            let last = strand.last().map(|last| last.resolved(&home));
            if let Some(last) = last
                && let (Some(spot), Some(end)) = (bones.get(&last), bones.get(&end))
            {
                let tail = spot
                    .world
                    .inverse()
                    .transform_point3(end.world.translation.into());
                bone_mut(bench, &last)?.tail.get_or_insert(tail);
            }
        }
        for swing in &mut swings {
            swing.strands.retain(|strand| !strand.is_empty());
        }
        swings.retain(|swing| !swing.strands.is_empty());
        bench.definition(&self.part)?.swings = swings;
        let stem = match (
            &self.name,
            strands.first().and_then(|strand| strand.first()),
        ) {
            (Some(name), _) => name.clone(),
            (None, Some(first)) => first.key.clone(),
            (None, None) => return Err("give the `bones` that swing".to_owned()),
        };
        let usual = SwingKind::LongHair;
        make_swing(
            bench,
            &self.part,
            stem.as_str(),
            strands,
            usual,
            &self.swing,
        )
    }
}

/// Fills the body with balls and capsules for swinging parts to bounce off.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct FillBody {}

impl Act for FillBody {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bare = Document {
            outfits: BTreeMap::new(),
            ..bench.document.clone()
        };
        let model = to_model(&bare, None, Purpose::Engine).map_err(words)?;
        let anatomy = Anatomy::recognize(&model);
        let worlds = model.world_transforms();
        let bones = bench.bones();
        let mut made: Vec<Collider> = Vec::new();
        for found in body_colliders(&model, &anatomy) {
            let human = HumanBone::ALL
                .iter()
                .copied()
                .find(|human| anatomy.node(*human) == Some(found.node));
            let Some((human, bone)) = human.and_then(|human| Some((human, bones.human(human)?)))
            else {
                continue;
            };
            let Some(spot) = bones.get(bone) else {
                continue;
            };
            let back = spot.world.inverse();
            let placed =
                |at: Vec3| back.transform_point3(worlds[found.node.index()].transform_point3(at));
            let shape = match found.shape {
                ColliderShape::Sphere { center, radius } => ColliderShape::Sphere {
                    center: placed(center),
                    radius,
                },
                ColliderShape::Capsule { start, end, radius } => ColliderShape::Capsule {
                    start: placed(start),
                    end: placed(end),
                    radius,
                },
                shape @ ColliderShape::Plane { .. } => shape,
            };
            let key = KeyMaker::new().make(&format!("body {}", human.name()), "body");
            made.push(Collider::new(key, bone.clone(), shape));
        }
        if made.is_empty() {
            return Err("the body has no limbs with skin to fill".to_owned());
        }
        let held = &mut bench.document.body.skeleton.colliders;
        held.retain(|held| !made.iter().any(|made| made.key == held.key));
        held.extend(made);
        let places: Vec<PartRef> = bench.document.parts().map(|(place, _)| place).collect();
        let bones = bench.bones();
        for place in places {
            let home = Scope::Part(place.clone());
            let mut swings = bench.part(&place)?.definition.swings.clone();
            for swing in swings.iter_mut().filter(|swing| swing.colliders.is_empty()) {
                let whole = |strand: &Vec<ElementRef>| {
                    let bones = strand.iter().map(|bone| bone.resolved(&home));
                    bones.collect()
                };
                let strands: Vec<Vec<ElementRef>> = swing.strands.iter().map(whole).collect();
                swing.colliders = near_colliders(bench, &bones, &strands);
            }
            if swings != bench.part(&place)?.definition.swings {
                bench.definition(&place)?.swings = swings;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetCollider {
    collider: Key,
    bone: String,
    from: Vec3,
    to: Option<Vec3>,
    radius: f32,
}

impl Act for SetCollider {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bone = bench.bone(&self.bone, None)?;
        if !matches!(bone.scope, Scope::Owner(_)) {
            return Err(format!(
                "{bone} belongs to a part; colliders sit on the body"
            ));
        }
        let bones = bench.bones();
        let world = bones.get(&bone).map(|spot| spot.world.inverse());
        let inside = |at: Vec3| world.map_or(at, |world| world.transform_point3(at));
        let shape = match self.to {
            Some(to) => ColliderShape::Capsule {
                start: inside(self.from),
                end: inside(to),
                radius: self.radius,
            },
            None => ColliderShape::Sphere {
                center: inside(self.from),
                radius: self.radius,
            },
        };
        let colliders = &mut bench.document.body.skeleton.colliders;
        match colliders
            .iter_mut()
            .find(|collider| collider.key == self.collider)
        {
            Some(known) => (known.bone, known.shape) = (bone, shape),
            None => colliders.push(Collider::new(self.collider.clone(), bone, shape)),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Remove {
    bone: Option<String>,
    swing: Option<ElementRef>,
    collider: Option<Key>,
    pose: Option<Key>,
    expression: Option<Key>,
    morph: Option<ElementRef>,
}

fn remove_bone(bench: &mut Bench, name: &str) -> Told<()> {
    let bone = bench.bone(name, None)?;
    let before = bench.bones();
    let parent = before.get(&bone).and_then(|spot| spot.parent.clone());
    let children: Vec<ElementRef> = before.children(&bone).into_iter().cloned().collect();
    for child in &children {
        bone_mut(bench, child)?.parent.clone_from(&parent);
    }
    let places: Vec<PartRef> = bench.document.parts().map(|(place, _)| place).collect();
    for place in places {
        let home = home(&place);
        let used = bench
            .part(&place)?
            .mesh
            .weights
            .as_ref()
            .is_some_and(|weights| {
                weights
                    .joints
                    .iter()
                    .any(|joint| joint.resolved(&home) == bone)
            });
        if !used {
            continue;
        }
        let before = bench.poly(&place)?;
        let mut after = before.clone();
        let own = group(&mut after, &place, &bone);
        if let Some(parent) = &parent {
            let above = group(&mut after, &place, parent);
            after.vertex_groups.weights.edit_rows(|_, row| {
                let moved: f32 = row
                    .iter()
                    .filter(|influence| influence.group == own)
                    .map(|influence| influence.weight)
                    .sum();
                row.retain(|influence| influence.group != own);
                match row.iter_mut().find(|influence| influence.group == above) {
                    Some(influence) => influence.weight += moved,
                    None => row.push(Influence {
                        group: above,
                        weight: moved,
                    }),
                }
                settle(row);
            });
        }
        after.vertex_groups.remove_group(own);
        bench.put(&place, &before, after)?;
    }
    let bones = match &bone.scope {
        Scope::Part(place) => &mut bench.definition(place)?.bones,
        _ => &mut bench.document.body.skeleton.bones,
    };
    bones.retain(|held| held.key != bone.key);
    settle_children(bench, &before, &bone)
}

impl Act for Remove {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let mut removed = 0;
        let mut found = |was_there: bool, what: &str, name: &dyn std::fmt::Display| {
            removed += 1;
            match was_there {
                true => Ok(()),
                false => Err(format!("there is no {what} {name}")),
            }
        };
        if let Some(bone) = &self.bone {
            remove_bone(bench, bone)?;
            found(true, "bone", bone)?;
        }
        if let Some(swing) = &self.swing {
            let Scope::Part(place) = &swing.scope else {
                return Err("write the swing as owner/part#swing".to_owned());
            };
            let swings = &mut bench.definition(place)?.swings;
            let before = swings.len();
            swings.retain(|held| held.key != swing.key);
            found(swings.len() < before, "swing", swing)?;
        }
        if let Some(morph) = &self.morph {
            let Scope::Part(place) = &morph.scope else {
                return Err("write the morph as owner/part#morph".to_owned());
            };
            bench.part(place)?;
            if let Some(part) = bench.document.part_mut(place) {
                let morphs = &mut part.edited_mesh_mut().morphs;
                let before = morphs.len();
                morphs.retain(|held| held.key != morph.key);
                found(morphs.len() < before, "morph", morph)?;
            }
        }
        if let Some(collider) = &self.collider {
            let colliders = &mut bench.document.body.skeleton.colliders;
            let before = colliders.len();
            colliders.retain(|held| held.key != *collider);
            found(colliders.len() < before, "collider", collider)?;
        }
        if let Some(pose) = &self.pose {
            let was_there = bench.document.poses.remove(pose).is_some();
            found(was_there, "pose", pose)?;
        }
        if let Some(expression) = &self.expression {
            let expressions = &mut bench.document.body.expressions;
            let before = expressions.len();
            expressions.retain(|held| held.key != *expression);
            found(expressions.len() < before, "expression", expression)?;
        }
        if removed == 0 {
            return Err("name what to remove".to_owned());
        }
        bench.document.drop_broken_references();
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetPose {
    pose: Key,
    name: Option<String>,
    #[serde(default)]
    bones: BTreeMap<String, Vec3>,
    #[serde(default)]
    expressions: BTreeMap<Key, f32>,
    #[serde(default = "yes")]
    check: bool,
}

fn yes() -> bool {
    true
}

impl Act for SetPose {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bones = bench.bones();
        let mut turns = BTreeMap::new();
        for (name, degrees) in &self.bones {
            let bone = bench.bone(name, None)?;
            let transform = turned(&bones, &bone, *degrees);
            turns.insert(
                bone,
                transform.ok_or_else(|| format!("there is no bone {name}"))?,
            );
        }
        let pose = Pose {
            name: self.name.clone().unwrap_or_else(|| self.pose.to_string()),
            role: None,
            check: self.check,
            bones: turns,
            shapes: BTreeMap::new(),
            expressions: self.expressions.clone(),
        };
        bench.document.poses.insert(self.pose.clone(), pose);
        Ok(())
    }
}

type Turn = (HumanBone, [f32; 3]);

const STANDARD: [(&str, &str, &[Turn]); 8] = [
    (
        "arms-down",
        "Arms down",
        &[
            (HumanBone::LeftUpperArm, [0.0, 0.0, -70.0]),
            (HumanBone::RightUpperArm, [0.0, 0.0, 70.0]),
        ],
    ),
    (
        "arms-up",
        "Arms up",
        &[
            (HumanBone::LeftUpperArm, [0.0, 0.0, 60.0]),
            (HumanBone::RightUpperArm, [0.0, 0.0, -60.0]),
            (HumanBone::LeftShoulder, [0.0, 0.0, 12.0]),
            (HumanBone::RightShoulder, [0.0, 0.0, -12.0]),
        ],
    ),
    (
        "arms-front",
        "Arms to the front",
        &[
            (HumanBone::LeftUpperArm, [0.0, -80.0, 0.0]),
            (HumanBone::RightUpperArm, [0.0, 80.0, 0.0]),
        ],
    ),
    (
        "step",
        "A long step",
        &[
            (HumanBone::LeftUpperLeg, [-45.0, 0.0, 0.0]),
            (HumanBone::LeftLowerLeg, [40.0, 0.0, 0.0]),
            (HumanBone::RightUpperLeg, [25.0, 0.0, 0.0]),
            (HumanBone::RightLowerLeg, [20.0, 0.0, 0.0]),
        ],
    ),
    (
        "sit",
        "Sitting",
        &[
            (HumanBone::LeftUpperLeg, [-85.0, 0.0, 0.0]),
            (HumanBone::RightUpperLeg, [-85.0, 0.0, 0.0]),
            (HumanBone::LeftLowerLeg, [85.0, 0.0, 0.0]),
            (HumanBone::RightLowerLeg, [85.0, 0.0, 0.0]),
        ],
    ),
    (
        "legs-apart",
        "Legs apart",
        &[
            (HumanBone::LeftUpperLeg, [0.0, 0.0, 30.0]),
            (HumanBone::RightUpperLeg, [0.0, 0.0, -30.0]),
        ],
    ),
    (
        "twist",
        "Turned at the waist",
        &[
            (HumanBone::Spine, [0.0, 20.0, 0.0]),
            (HumanBone::Chest, [0.0, 20.0, 0.0]),
        ],
    ),
    (
        "bow",
        "Bent forwards",
        &[
            (HumanBone::Spine, [30.0, 0.0, 0.0]),
            (HumanBone::Chest, [20.0, 0.0, 0.0]),
        ],
    ),
];

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct StandardPoses {}

impl Act for StandardPoses {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let bones = bench.bones();
        let mut made = BTreeSet::new();
        for (key, name, turns) in STANDARD {
            let turns: BTreeMap<ElementRef, rikka_rk3d::BoneTransform> = turns
                .iter()
                .filter_map(|(bone, degrees)| {
                    let bone = bones.human(*bone)?;
                    Some((bone.clone(), turned(&bones, bone, Vec3::from(*degrees))?))
                })
                .collect();
            if turns.is_empty() {
                continue;
            }
            let key = Key::new(key).map_err(words)?;
            made.insert(key.clone());
            bench.document.poses.entry(key).or_insert(Pose {
                name: name.to_owned(),
                role: None,
                check: true,
                bones: turns,
                shapes: BTreeMap::new(),
                expressions: BTreeMap::new(),
            });
        }
        match made.is_empty() {
            true => Err("the body has no humanoid bones to pose".to_owned()),
            false => {
                bench.note(format!("check poses: {}", listed(made)));
                Ok(())
            }
        }
    }
}
