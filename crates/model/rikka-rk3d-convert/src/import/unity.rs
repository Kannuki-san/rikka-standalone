use std::collections::BTreeSet;

use glam::{Quat, Vec3};
use rikka_model_core::{NodeId, Transform};
use rikka_rk3d::{
    Axes, Collider, ColliderShape, ConstraintSource, ConstraintStage, ElementRef, Expression,
    MorphBind, ParentSource, Role, Rule, Swing, Viseme, WorldUp,
};
use rikka_unity::{
    ConstraintKind, UnityAvatar, UnityComponent, UnityComponentKind, UnityFields, UnityValue,
};
use rustc_hash::FxHashMap;

use super::Reading;
use crate::swinging::{
    Curve, CurveKey, Limit, LimitKind, PhysBone, feel_of_physbone, limit_of_physbone,
    radius_of_physbone,
};
use crate::unity_axes::{from_euler, point, rotation};
use crate::unity_names::{BUILT_IN, ConstraintNames, VRC};

const AFFECTS: [&str; 3] = ["X", "Y", "Z"];
const LIP_SYNC_BY_VISEMES: i64 = 3;

fn curve(fields: &UnityFields, name: &str) -> Curve {
    Curve {
        value: fields.number(name).unwrap_or(0.0),
        keys: keys(fields, &format!("{name}Curve")),
    }
}

fn keys(fields: &UnityFields, name: &str) -> Vec<CurveKey> {
    let mut keys: Vec<CurveKey> = fields
        .fields(name)
        .map(|curve| curve.items("m_Curve"))
        .unwrap_or_default()
        .iter()
        .filter_map(|key| match key {
            UnityValue::Fields(key) => Some(CurveKey {
                time: key.number("time")?,
                value: key.number("value")?,
                in_slope: finite(key.number("inSlope")),
                out_slope: finite(key.number("outSlope")),
            }),
            _ => None,
        })
        .collect();
    keys.dedup_by(|later, earlier| later.time <= earlier.time);
    keys
}

fn finite(value: Option<f32>) -> f32 {
    value.filter(|value| value.is_finite()).unwrap_or(0.0)
}

impl Reading<'_> {
    pub(super) fn read_unity(&mut self) {
        let model = self.model;
        let Some(source) = model.extensions.get::<UnityAvatar>() else {
            return;
        };
        let mut colliders: FxHashMap<usize, ElementRef> = FxHashMap::default();
        for (index, component) in source.components.iter().enumerate() {
            if component.kind == UnityComponentKind::PhysBoneCollider
                && let Some(place) = self.unity_collider(component)
            {
                colliders.insert(index, place);
            }
        }
        for (index, component) in source.components.iter().enumerate() {
            match component.kind {
                UnityComponentKind::PhysBone => self.physbone(component, &colliders),
                UnityComponentKind::VrcConstraint(kind) => {
                    self.unity_constraint(index, kind, component, &VRC);
                }
                UnityComponentKind::BuiltInConstraint(kind) => {
                    self.unity_constraint(index, kind, component, &BUILT_IN);
                }
                UnityComponentKind::AvatarDescriptor => self.descriptor(component),
                UnityComponentKind::PhysBoneCollider
                | UnityComponentKind::ContactSender
                | UnityComponentKind::ContactReceiver => {}
            }
        }
    }

    fn held(component: &UnityComponent) -> Option<(NodeId, Transform)> {
        let root = component.fields.placed("rootTransform");
        root.or_else(|| Some((component.node?, component.offset)))
    }

    fn placed(&self, fields: &UnityFields, offset: &Transform, at: usize) -> (Vec3, Quat) {
        let own = Transform {
            translation: fields.vector("position").unwrap_or(Vec3::ZERO),
            rotation: fields.rotation("rotation").unwrap_or(Quat::IDENTITY),
            scale: Vec3::ONE,
        };
        let whole = Transform::from_matrix(offset.to_matrix() * own.to_matrix());
        (
            self.bones.local_point(at, point(whole.translation)),
            rotation(whole.rotation).normalize(),
        )
    }

    fn unity_collider(&mut self, component: &UnityComponent) -> Option<ElementRef> {
        let fields = &component.fields;
        let (node, offset) = Self::held(component)?;
        let at = self.bones.index(node)?;
        let (center, turn) = self.placed(fields, &offset, at);
        let radius = self
            .bones
            .local_length(at, fields.number("radius").unwrap_or(0.0));
        let height = self
            .bones
            .local_length(at, fields.number("height").unwrap_or(0.0));
        let shape = match fields.integer("shapeType") {
            Some(1) => {
                let reach = turn * Vec3::Y * (height / 2.0 - radius).max(0.0);
                ColliderShape::Capsule {
                    start: center - reach,
                    end: center + reach,
                    radius,
                }
            }
            Some(2) => ColliderShape::Plane {
                center,
                normal: turn * Vec3::Y,
            },
            _ => ColliderShape::Sphere { center, radius },
        };
        let key = self.bones.key(at).clone();
        let collider = Collider {
            bone: match self.bones.owners[at] {
                Some(_) => ElementRef::local(key.clone()),
                None => ElementRef::body(key.clone()),
            },
            key,
            name: self.model.node(node).name.clone(),
            shape,
            inside: fields.flag("insideBounds").unwrap_or(false),
        };
        Some(self.add_collider(at, collider))
    }

    fn physbone(&mut self, component: &UnityComponent, colliders: &FxHashMap<usize, ElementRef>) {
        let fields = &component.fields;
        let Some((root, _)) = Self::held(component) else {
            return;
        };
        let Some(first) = self.bones.index(root) else {
            return;
        };
        let ignored: BTreeSet<usize> = fields
            .nodes("ignoreTransforms")
            .filter_map(|node| self.bones.index(node))
            .collect();
        let bones: Vec<usize> = (first..self.bones.len())
            .filter(|&at| {
                let chain: Vec<usize> =
                    std::iter::successors(Some(at), |&bone| self.bones.parent(bone))
                        .take(self.bones.len())
                        .collect();
                chain
                    .iter()
                    .position(|&bone| bone == first)
                    .is_some_and(|root| !chain[..root].iter().any(|bone| ignored.contains(bone)))
            })
            .collect();
        let limit = Limit {
            kind: match fields.integer("limitType") {
                Some(1) => LimitKind::Angle,
                Some(2) => LimitKind::Hinge,
                Some(3) => LimitKind::Polar,
                _ => LimitKind::None,
            },
            max_angle_x: curve(fields, "maxAngleX"),
            max_angle_z: curve(fields, "maxAngleZ"),
            rotation: fields.vector("limitRotation").unwrap_or(Vec3::ZERO),
        };
        let radius = curve(fields, "radius");
        let endpoint = self.bones.local_point(
            first,
            point(fields.vector("endpointPosition").unwrap_or(Vec3::ZERO)),
        );
        let leaves_forks_still = !matches!(fields.integer("multiChildType"), Some(1 | 2));
        let physbone = PhysBone {
            is_first_version: fields.integer("version") == Some(0),
            is_advanced: fields.integer("integrationType") == Some(1),
            pull: curve(fields, "pull"),
            spring: curve(fields, "spring"),
            stiffness: curve(fields, "stiffness"),
            gravity: curve(fields, "gravity"),
            gravity_falloff: curve(fields, "gravityFalloff"),
            immobile: curve(fields, "immobile"),
            is_immobile_in_world_only: fields.integer("immobileType") == Some(1),
            max_stretch: curve(fields, "maxStretch"),
            max_squish: curve(fields, "maxSquish"),
        };
        let known: BTreeSet<usize> = bones.iter().copied().collect();
        let below = |at: usize| -> Vec<usize> {
            let bones = known.iter().copied();
            bones
                .filter(|&bone| self.bones.parent(bone) == Some(at))
                .collect()
        };
        let heads = below(first);
        let stays = leaves_forks_still && heads.len() > 1;
        let mut waiting = match stays {
            true => heads,
            false => vec![first],
        };
        waiting.reverse();
        let mut strands: Vec<Vec<usize>> = Vec::new();
        while let Some(head) = waiting.pop() {
            let mut strand = vec![head];
            while let [next, others @ ..] = below(strand[strand.len() - 1]).as_slice() {
                strand.push(*next);
                waiting.extend(others);
            }
            strands.push(strand);
        }
        if endpoint != Vec3::ZERO {
            for strand in &strands {
                self.end_bone(strand[strand.len() - 1], endpoint);
            }
        }
        let longest = strands.iter().max_by_key(|strand| strand.len());
        let mut lengths: Vec<f32> = longest
            .into_iter()
            .flat_map(|strand| strand.windows(2))
            .map(|pair| {
                let (one, other) = (self.bones.position(pair[0]), self.bones.position(pair[1]));
                one.distance(other)
            })
            .collect();
        if endpoint != Vec3::ZERO {
            lengths.push(endpoint.length());
        }
        let count = lengths.len();
        let thickness = Curve {
            value: self.bones.local_length(first, radius.value),
            keys: radius.keys,
        };
        let swing = Swing {
            name: self.model.node(root).name.clone(),
            radius: radius_of_physbone(&thickness, count),
            limit: limit_of_physbone(&limit, count),
            colliders: fields
                .components("colliders")
                .filter_map(|collider| colliders.get(&collider).cloned())
                .collect(),
            ..Swing::new(
                self.bones.key(first).clone(),
                Vec::new(),
                feel_of_physbone(&physbone, &lengths),
            )
        };
        self.add_swing(strands, &swing);
    }

    fn unity_constraint(
        &mut self,
        order: usize,
        kind: ConstraintKind,
        component: &UnityComponent,
        names: &ConstraintNames,
    ) {
        let fields = &component.fields;
        if fields.flag(names.active) == Some(false) {
            return;
        }
        let node = fields.node("TargetTransform").or(component.node);
        let Some(at) = node.and_then(|node| self.bones.index(node)) else {
            return;
        };
        let sources = self.constraint_sources(fields, names);
        if sources.is_empty() || sources.iter().all(|source| source.bone == at) {
            return;
        }
        let axes = |prefix: &str| {
            let [x, y, z] =
                AFFECTS.map(|axis| fields.flag(&format!("{prefix}{axis}")).unwrap_or(true));
            Axes { x, y, z }
        };
        let vector = |name: &str| fields.vector(name).unwrap_or(Vec3::ZERO);
        let turn = |name: &str| from_euler(vector(name));
        let local = fields.flag("SolveInLocalSpace").unwrap_or(false);
        let freeze_to_world = fields.flag("FreezeToWorld").unwrap_or(false);
        let up = fields
            .node(names.up_object)
            .and_then(|node| self.bones.index(node));
        let weight = fields.number(names.weight).unwrap_or(1.0);
        let length = |vector: Vec3| self.bones.local_point(at, point(vector));
        let position_at_rest = length(vector(names.position_at_rest));
        let position_offset = length(vector(names.position_offset));
        let plain = |seen: &dyn Fn(usize) -> ElementRef| -> Vec<ConstraintSource> {
            sources
                .iter()
                .map(|source| ConstraintSource {
                    bone: seen(source.bone),
                    weight: source.weight,
                })
                .collect()
        };
        self.add_constraint(
            at,
            order as i32,
            ConstraintStage::BeforePhysics,
            weight,
            |seen| match kind {
                ConstraintKind::Position => Rule::Position {
                    sources: plain(seen),
                    axes: axes(names.position_axes),
                    at_rest: position_at_rest,
                    offset: position_offset,
                    local,
                    freeze_to_world,
                },
                ConstraintKind::Rotation => Rule::Rotation {
                    sources: plain(seen),
                    axes: axes(names.rotation_axes),
                    at_rest: turn(names.rotation_at_rest),
                    offset: turn(names.rotation_offset),
                    local,
                    freeze_to_world,
                },
                ConstraintKind::Scale => Rule::Scale {
                    sources: plain(seen),
                    axes: axes(names.scale_axes),
                    at_rest: fields.vector(names.scale_at_rest).unwrap_or(Vec3::ONE),
                    offset: fields.vector(names.scale_offset).unwrap_or(Vec3::ONE),
                    local,
                    freeze_to_world,
                },
                ConstraintKind::Parent => Rule::Parent {
                    sources: sources
                        .iter()
                        .map(|source| ParentSource {
                            bone: seen(source.bone),
                            weight: source.weight,
                            position_offset: point(source.position_offset),
                            rotation_offset: from_euler(source.rotation_offset),
                        })
                        .collect(),
                    position_axes: axes(names.position_axes),
                    rotation_axes: axes(names.rotation_axes),
                    position_at_rest,
                    rotation_at_rest: turn(names.rotation_at_rest),
                    local,
                    freeze_to_world,
                },
                ConstraintKind::Aim => Rule::Aim {
                    sources: plain(seen),
                    axes: axes(names.rotation_axes),
                    aim_axis: point(vector(names.aim_axis)),
                    up_axis: point(vector(names.up_axis)),
                    world_up: match (fields.integer(names.up_kind), up) {
                        (Some(1), Some(up)) => WorldUp::Bone { bone: seen(up) },
                        (Some(2), Some(up)) => WorldUp::BoneAxis {
                            bone: seen(up),
                            axis: point(vector(names.up_vector)),
                        },
                        (Some(3), _) => WorldUp::Vector {
                            direction: point(vector(names.up_vector)),
                        },
                        (Some(4), _) => WorldUp::None,
                        _ => WorldUp::Scene,
                    },
                    at_rest: turn(names.rotation_at_rest),
                    offset: turn(names.rotation_offset),
                    local,
                    freeze_to_world,
                },
                ConstraintKind::LookAt => Rule::LookAt {
                    sources: plain(seen),
                    roll: fields.number(names.roll).unwrap_or(0.0),
                    up: up
                        .filter(|_| fields.flag(names.uses_up).unwrap_or(false))
                        .map(seen),
                    at_rest: turn(names.rotation_at_rest),
                    offset: turn(names.rotation_offset),
                    local,
                    freeze_to_world,
                },
            },
        );
    }

    fn constraint_sources(&self, fields: &UnityFields, names: &ConstraintNames) -> Vec<Pull> {
        let listed: Vec<&UnityFields> = match fields.get(names.sources) {
            Some(UnityValue::List(items)) => items.iter().filter_map(as_fields).collect(),
            Some(UnityValue::Fields(items)) => items.values().filter_map(as_fields).collect(),
            _ => Vec::new(),
        };
        let offsets = |name: &str, at: usize| {
            fields.items(name).get(at).and_then(as_fields).map(|held| {
                Vec3::new(
                    held.number("x").unwrap_or(0.0),
                    held.number("y").unwrap_or(0.0),
                    held.number("z").unwrap_or(0.0),
                )
            })
        };
        listed
            .into_iter()
            .enumerate()
            .filter_map(|(at, source)| {
                let bone = self.bones.index(source.node(names.source)?)?;
                let own = |name: &str| source.vector(name).unwrap_or(Vec3::ZERO);
                Some(Pull {
                    bone,
                    weight: source.number(names.source_weight).unwrap_or(1.0),
                    position_offset: offsets("m_TranslationOffsets", at)
                        .unwrap_or_else(|| own("ParentPositionOffset")),
                    rotation_offset: offsets("m_RotationOffsets", at)
                        .unwrap_or_else(|| own("ParentRotationOffset")),
                })
            })
            .filter(|pull| pull.weight > 0.0)
            .collect()
    }

    fn descriptor(&mut self, component: &UnityComponent) {
        let fields = &component.fields;
        if fields.integer("lipSync") == Some(LIP_SYNC_BY_VISEMES)
            && let Some(mesh) = fields.node("VisemeSkinnedMesh")
        {
            self.visemes(mesh, fields.items("VisemeBlendShapes"));
        }
    }

    fn named_morph(&self, node: NodeId, name: &str) -> Vec<MorphBind> {
        let target = self.model.node(node).mesh.and_then(|mesh| {
            self.model
                .mesh(mesh)
                .morph_targets
                .iter()
                .position(|target| target.name == name)
        });
        target
            .map(|target| self.morph_binds(node, target as u32, 1.0))
            .unwrap_or_default()
    }

    fn visemes(&mut self, node: NodeId, names: &[UnityValue]) {
        for (sound, name) in Viseme::ALL.into_iter().zip(names) {
            let UnityValue::Text(name) = name else {
                continue;
            };
            let morphs = self.named_morph(node, name);
            if morphs.is_empty() {
                continue;
            }
            let key = self.expressions.make(name, "viseme");
            self.document.body.expressions.push(Expression {
                roles: vec![Role::Viseme { sound }],
                morphs,
                ..Expression::new(key, name.clone())
            });
        }
    }
}

fn as_fields(value: &UnityValue) -> Option<&UnityFields> {
    match value {
        UnityValue::Fields(fields) => Some(fields),
        _ => None,
    }
}

struct Pull {
    bone: usize,
    weight: f32,
    position_offset: Vec3,
    rotation_offset: Vec3,
}
