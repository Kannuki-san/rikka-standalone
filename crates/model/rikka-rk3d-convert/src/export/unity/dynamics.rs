use std::collections::{BTreeMap, BTreeSet};

use glam::{Quat, Vec3};
use rikka_model_core::NodeId;
use rikka_rk3d::{
    Axes, Collider, ColliderShape, Constraint, ConstraintSource, ConstraintStage, Contact,
    ContactContent, ContactShape, Curve, CurveKey, Document, ElementRef, Immobile, LimitKind,
    MultiChild, Owner, PartRef, Permission, PhysBone, PhysBoneIntegration, PhysBoneVersion,
    ReceiverKind, Rule, Scope, Swing, WorldUp,
};
use rikka_unity::{ConstraintKind, ModelObject, UnityYaml};

use super::assets::Assets;
use super::avatar::Avatar;
use super::prefab::{Added, Fields, Holder, Prefab, Record};
use super::rank::Counts;
use super::script::Script;
use crate::swinging::physbone_of_swing;
use crate::unity_axes::{point, rotation, to_euler};
use crate::unity_names::VRC;

const GROUP: &str = "Dynamics";
const BODY: &str = "Body";
const SOURCE_SLOTS: usize = 16;
const GLOBAL_COLLIDER_LIMIT: usize = 4;
const TAG_LIMIT: usize = 16;
const AVATAR_CONTENT: i32 = 1;
const WORLD_CONTENT: i32 = 2;
const EVERY_CONTENT: i32 = -1;

pub(super) struct Dynamics<'a> {
    avatar: &'a Avatar,
    colliders: BTreeMap<ElementRef, i64>,
    pub(super) parts: BTreeMap<PartRef, Added>,
    pub(super) counts: Counts,
    swinging: BTreeSet<NodeId>,
    constrained: BTreeSet<NodeId>,
    sources: BTreeMap<NodeId, Vec<NodeId>>,
}

struct Group<'d> {
    home: Scope,
    name: String,
    swings: &'d [Swing],
    colliders: &'d [Collider],
    contacts: &'d [Contact],
    constraints: &'d [Constraint],
}

impl Group<'_> {
    fn is_empty(&self) -> bool {
        self.swings.is_empty()
            && self.colliders.is_empty()
            && self.contacts.is_empty()
            && self.constraints.is_empty()
    }
}

impl<'a> Dynamics<'a> {
    pub(super) fn new(avatar: &'a Avatar) -> Dynamics<'a> {
        Dynamics {
            avatar,
            colliders: BTreeMap::new(),
            parts: BTreeMap::new(),
            counts: Counts::default(),
            swinging: BTreeSet::new(),
            constrained: BTreeSet::new(),
            sources: BTreeMap::new(),
        }
    }

    pub(super) fn write(&mut self, assets: &mut Assets<'_>, prefab: &mut Prefab) {
        let document = assets.document;
        let skeleton = &document.body.skeleton;
        let mut groups = vec![Group {
            home: Scope::Owner(Owner::Body),
            name: BODY.to_owned(),
            swings: &[],
            colliders: &skeleton.colliders,
            contacts: &[],
            constraints: &skeleton.constraints,
        }];
        for place in self.avatar.built.resolved.parts.keys() {
            if let Some(part) = document.part(place) {
                let held = &part.definition;
                groups.push(Group {
                    home: Scope::Part(place.clone()),
                    name: self.name_of(place).unwrap_or(&held.name).to_owned(),
                    swings: &held.swings,
                    colliders: &held.colliders,
                    contacts: &held.contacts,
                    constraints: &held.constraints,
                });
            }
            if document
                .part(place)
                .is_some_and(|part| part.definition.targets.mmd.is_some())
            {
                assets.lose("the rigid bodies of MMD are not kept");
            }
        }
        groups.retain(|group| !group.is_empty());
        if groups.is_empty() {
            return;
        }
        let root = prefab.add_child(None, GROUP);
        let holders: Vec<Added> = groups
            .iter()
            .map(|group| prefab.add_child(Some(root), &group.name))
            .collect();
        for (group, &holder) in groups.iter().zip(&holders) {
            if let Scope::Part(place) = &group.home {
                self.parts.insert(place.clone(), holder);
            }
            for collider in group.colliders {
                self.collider(prefab, holder, &group.home, collider);
            }
        }
        for (group, &holder) in groups.iter().zip(&holders) {
            for swing in group.swings {
                self.swing(assets, prefab, holder, &group.home, swing);
            }
            for contact in group.contacts {
                self.contact(assets, prefab, holder, &group.home, contact);
            }
            for constraint in group.constraints {
                self.constraint(assets, prefab, holder, &group.home, constraint);
            }
        }
        self.warn(assets);
        self.counts.constraint_depth = self.depth();
    }

    fn name_of(&self, place: &PartRef) -> Option<&str> {
        let shown = self.avatar.built.parts.get(place)?;
        Some(&self.avatar.built.model.node(shown.node).name)
    }

    fn node(&self, bone: &ElementRef, home: &Scope) -> Option<NodeId> {
        self.avatar.built.rig.get(&bone.resolved(home)).copied()
    }

    fn transform(&self, prefab: &mut Prefab, node: NodeId) -> UnityYaml {
        prefab.borrow(ModelObject::Transform, self.avatar.path(node))
    }

    fn collider(&mut self, prefab: &mut Prefab, holder: Added, home: &Scope, collider: &Collider) {
        let Some(node) = self.node(&collider.bone, home) else {
            return;
        };
        let (kind, center, turn, radius, height) = match collider.shape {
            ColliderShape::Sphere { center, radius } => (0, center, Quat::IDENTITY, radius, 0.0),
            ColliderShape::Capsule { start, end, radius } => {
                let along = end - start;
                let turn = along.try_normalize().map_or(Quat::IDENTITY, |along| {
                    Quat::from_rotation_arc(Vec3::Y, along)
                });
                let height = along.length() + 2.0 * radius;
                (1, (start + end) / 2.0, turn, radius, height)
            }
            ColliderShape::Plane { center, normal } => {
                let turn = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
                (2, center, turn, 0.0, 0.0)
            }
        };
        let mut fields = Record::default();
        fields
            .set("rootTransform", self.transform(prefab, node))
            .set("shapeType", kind)
            .set("insideBounds", collider.inside)
            .set("radius", radius)
            .set("height", height)
            .set("position", point(center))
            .set("rotation", rotation(turn))
            .set("bonesAsSpheres", collider.bones_as_spheres)
            .set("isGlobalCollider", collider.global);
        let object = prefab.add_child(Some(holder), &collider.name);
        let id = prefab.add_component(Holder::Added(object), Script::PhysBoneCollider, fields);
        let place = ElementRef {
            scope: home.clone(),
            key: collider.key.clone(),
        };
        self.colliders.insert(place, id);
        self.counts.colliders += 1;
        self.counts.global_colliders += usize::from(collider.global);
    }

    fn swing(
        &mut self,
        assets: &mut Assets<'_>,
        prefab: &mut Prefab,
        holder: Added,
        home: &Scope,
        swing: &Swing,
    ) {
        let model = &self.avatar.built.model;
        let strands: Vec<Vec<NodeId>> = swing
            .strands
            .iter()
            .map(|strand| {
                let nodes = strand.iter().filter_map(|bone| self.node(bone, home));
                nodes.collect::<Vec<NodeId>>()
            })
            .filter(|strand| !strand.is_empty())
            .collect();
        let Some(&first) = strands.first().and_then(|strand| strand.first()) else {
            return;
        };
        let hangs = |node: NodeId, from: NodeId| {
            std::iter::successors(Some(node), |&node| model.node(node).parent)
                .any(|above| above == from)
        };
        let heads: Vec<NodeId> = strands.iter().map(|strand| strand[0]).collect();
        let parent = model.node(first).parent;
        let root = match heads.iter().all(|&head| hangs(head, first)) {
            true => first,
            false => match parent {
                Some(parent) if heads.iter().all(|&head| hangs(head, parent)) => parent,
                _ => {
                    for strand in &swing.strands {
                        let alone = Swing {
                            strands: vec![strand.clone()],
                            ..swing.clone()
                        };
                        self.swing(assets, prefab, holder, home, &alone);
                    }
                    return;
                }
            },
        };
        let is_kept = swing.is_described() && swing.physbone.is_some();
        let physbone = match &swing.physbone {
            Some(physbone) if is_kept => physbone.clone(),
            _ => {
                assets.adapt(format!(
                    "\"{}\" swings only about as before on a PhysBone",
                    swing.name
                ));
                let longest = strands.iter().max_by_key(|strand| strand.len());
                let mut lengths: Vec<f32> = longest
                    .into_iter()
                    .flat_map(|strand| strand.windows(2))
                    .map(|pair| model.node(pair[1]).transform.translation.length())
                    .collect();
                let tails = swing.strands.iter().filter_map(|strand| {
                    let last = strand.last()?.resolved(home);
                    tail_of(assets.document, &last)
                });
                let endpoint = tails.max_by(|one, other| one.length().total_cmp(&other.length()));
                lengths.extend(endpoint.map(Vec3::length));
                PhysBone {
                    endpoint: endpoint.unwrap_or(Vec3::ZERO),
                    multi_child: MultiChild::Ignore,
                    ignored: BTreeSet::new(),
                    ..physbone_of_swing(swing, &lengths)
                }
            }
        };
        let human: BTreeSet<NodeId> = self.avatar.humanoid.bones().map(|(_, node)| node).collect();
        if root == first && human.contains(&root) {
            assets.lose(format!(
                "\"{}\" swings a bone of the humanoid, which VRChat moves by itself",
                swing.name
            ));
        }
        let mut ignored: BTreeSet<NodeId> = physbone
            .ignored
            .iter()
            .filter_map(|bone| self.node(bone, home))
            .collect();
        let mut known: BTreeSet<NodeId> = strands.iter().flatten().copied().collect();
        known.insert(root);
        let mut chain = Vec::new();
        let mut waiting = vec![root];
        while let Some(node) = waiting.pop() {
            chain.push(node);
            for &child in &model.node(node).children {
                match known.contains(&child) && !ignored.contains(&child) {
                    true => waiting.push(child),
                    false => {
                        ignored.insert(child);
                    }
                }
            }
        }
        self.swinging
            .extend(chain.iter().filter(|&&node| root == first || node != root));
        let radius = Curve {
            value: swing.radius.value,
            keys: physbone.radius_keys.clone(),
        };
        let colliders: Vec<UnityYaml> = swing
            .colliders
            .iter()
            .filter_map(|collider| self.colliders.get(&collider.resolved(home)))
            .map(|id| UnityYaml::object(*id))
            .collect();
        self.counts.physbones += 1;
        self.counts.physbone_transforms += chain.len();
        self.counts.collision_checks += chain.len() * colliders.len();

        let transform = self.transform(prefab, root);
        let ignored: Vec<UnityYaml> = ignored
            .iter()
            .map(|node| self.transform(prefab, *node))
            .collect();
        let mut fields = Record::default();
        fields
            .set(
                "version",
                match physbone.version {
                    PhysBoneVersion::V1_0 => 0,
                    PhysBoneVersion::V1_1 => 1,
                },
            )
            .set(
                "integrationType",
                match physbone.integration {
                    PhysBoneIntegration::Simplified => 0,
                    PhysBoneIntegration::Advanced => 1,
                },
            )
            .set("rootTransform", transform)
            .set("ignoreTransforms", UnityYaml::Items(ignored))
            .set("ignoreOtherPhysBones", physbone.ignore_other_physbones)
            .set("endpointPosition", point(physbone.endpoint))
            .set(
                "multiChildType",
                match physbone.multi_child {
                    MultiChild::Ignore => 0,
                    MultiChild::First => 1,
                    MultiChild::Average => 2,
                },
            );
        let limit = &physbone.limit;
        curve(&mut fields.0, "pull", &physbone.pull);
        curve(&mut fields.0, "spring", &physbone.spring);
        curve(&mut fields.0, "stiffness", &physbone.stiffness);
        curve(&mut fields.0, "gravity", &physbone.gravity);
        curve(&mut fields.0, "gravityFalloff", &physbone.gravity_falloff);
        fields.set(
            "immobileType",
            match physbone.immobile_kind {
                Immobile::AllMotion => 0,
                Immobile::World => 1,
            },
        );
        curve(&mut fields.0, "immobile", &physbone.immobile);
        permission(
            &mut fields,
            "allowCollision",
            "collisionFilter",
            physbone.collision,
        );
        curve(&mut fields.0, "radius", &radius);
        fields.set("colliders", UnityYaml::Items(colliders)).set(
            "limitType",
            match limit.kind {
                LimitKind::None => 0,
                LimitKind::Angle => 1,
                LimitKind::Hinge => 2,
                LimitKind::Polar => 3,
            },
        );
        curve(&mut fields.0, "maxAngleX", &limit.max_angle_x);
        curve(&mut fields.0, "maxAngleZ", &limit.max_angle_z);
        fields
            .set("limitRotation", limit.rotation)
            .set("limitRotationXCurve", keys(&limit.rotation_x_keys))
            .set("limitRotationYCurve", keys(&limit.rotation_y_keys))
            .set("limitRotationZCurve", keys(&limit.rotation_z_keys));
        permission(
            &mut fields,
            "allowGrabbing",
            "grabFilter",
            physbone.grabbing,
        );
        permission(&mut fields, "allowPosing", "poseFilter", physbone.posing);
        fields
            .set("snapToHand", physbone.snap_to_hand)
            .set("grabMovement", physbone.grab_movement);
        curve(&mut fields.0, "maxStretch", &physbone.max_stretch);
        curve(&mut fields.0, "maxSquish", &physbone.max_squish);
        curve(&mut fields.0, "stretchMotion", &physbone.stretch_motion);
        fields
            .set("isAnimated", physbone.animated)
            .set("resetWhenDisabled", physbone.reset_when_disabled)
            .set("parameter", physbone.parameter.as_deref().unwrap_or(""));
        let object = prefab.add_child(Some(holder), &swing.name);
        prefab.add_component(Holder::Added(object), Script::PhysBone, fields);
    }

    fn contact(
        &mut self,
        assets: &mut Assets<'_>,
        prefab: &mut Prefab,
        holder: Added,
        home: &Scope,
        contact: &Contact,
    ) {
        let Some(node) = self.node(&contact.bone, home) else {
            return;
        };
        if contact.tags.len() > TAG_LIMIT {
            assets.lose(format!(
                "contact \"{}\" has more than {TAG_LIMIT} tags, of which VRChat takes the first",
                contact.name
            ));
        }
        let (kind, radius, height, size) = match contact.shape {
            ContactShape::Sphere { radius } => (0, radius, 0.0, Vec3::ONE),
            ContactShape::Capsule { radius, height } => (1, radius, height, Vec3::ONE),
            ContactShape::Box { size } => (2, 0.0, 0.0, size),
        };
        let tags = contact.tags.iter().take(TAG_LIMIT);
        let content = contact.content.iter().map(|content| match content {
            ContactContent::Avatar => AVATAR_CONTENT,
            ContactContent::World => WORLD_CONTENT,
        });
        let mut fields = Record::default();
        fields
            .set("rootTransform", self.transform(prefab, node))
            .set("shapeType", kind)
            .set("radius", radius)
            .set("height", height)
            .set("size", size)
            .set("position", point(contact.position))
            .set("rotation", rotation(contact.rotation))
            .set(
                "collisionTags",
                UnityYaml::items(tags.map(|tag| tag.as_str().into())),
            )
            .set("contentTypes", content.sum::<i32>())
            .set("localOnly", contact.local_only);
        let script = match &contact.receiver {
            None => Script::ContactSender,
            Some(receiver) => {
                fields
                    .set("allowSelf", receiver.allow_self)
                    .set("allowOthers", receiver.allow_others)
                    .set(
                        "receiverType",
                        match receiver.kind {
                            ReceiverKind::Constant => 0,
                            ReceiverKind::OnEnter => 1,
                            ReceiverKind::Proximity => 2,
                        },
                    )
                    .set("parameter", receiver.parameter.as_str())
                    .set("value", receiver.value)
                    .set("minVelocity", receiver.min_velocity);
                Script::ContactReceiver
            }
        };
        self.counts.contacts += 1;
        let object = prefab.add_child(Some(holder), &contact.name);
        prefab.add_component(Holder::Added(object), script, fields);
    }

    fn constraint(
        &mut self,
        assets: &mut Assets<'_>,
        prefab: &mut Prefab,
        holder: Added,
        home: &Scope,
        constraint: &Constraint,
    ) {
        let Some(node) = self.node(&constraint.bone, home) else {
            return;
        };
        let name = self.avatar.built.model.node(node).name.clone();
        if constraint.stage == ConstraintStage::AfterPhysics {
            assets.adapt(format!(
                "the constraint on \"{name}\" runs before the physics in VRChat"
            ));
        }
        let Some(Written {
            kind,
            sources,
            local,
            freeze,
            weight,
            mut own,
        }) = self.rule(assets, prefab, home, node, &name, &constraint.rule)
        else {
            return;
        };
        if sources.is_empty() {
            return;
        }
        if sources.len() > SOURCE_SLOTS {
            assets.lose(format!(
                "the constraint on \"{name}\" keeps only its first {SOURCE_SLOTS} sources"
            ));
        }
        let mut slots = Record::default();
        for slot in 0..SOURCE_SLOTS {
            let source = sources.get(slot);
            let mut held = Record::default();
            let transform = source.map(|source| self.transform(prefab, source.node));
            held.set(
                VRC.source,
                transform.unwrap_or_else(|| UnityYaml::object(0)),
            )
            .set(
                VRC.source_weight,
                source.map_or(0.0, |source| source.weight),
            )
            .set(
                "ParentPositionOffset",
                source.map_or(Vec3::ZERO, |source| source.position),
            )
            .set(
                "ParentRotationOffset",
                source.map_or(Vec3::ZERO, |source| source.rotation),
            );
            slots.set(format!("source{slot}"), held.into_yaml());
        }
        slots
            .set("totalLength", sources.len().min(SOURCE_SLOTS) as i32)
            .set("overflowList", UnityYaml::Items(Vec::new()));
        let mut fields = Record::default();
        fields
            .set(VRC.active, constraint.enabled)
            .set(VRC.weight, (constraint.weight * weight).clamp(0.0, 1.0))
            .set("TargetTransform", self.transform(prefab, node))
            .set("Locked", 1)
            .set(VRC.sources, slots.into_yaml())
            .set("FreezeToWorld", freeze)
            .set("RebakeOffsetsWhenUnfrozen", 0)
            .set("SolveInLocalSpace", local);
        fields.0.append(&mut own.0);
        self.constrained.insert(node);
        self.sources
            .entry(node)
            .or_default()
            .extend(sources.iter().map(|source| source.node));
        self.counts.constraints += 1;
        let object = prefab.add_child(Some(holder), &name);
        prefab.add_component(Holder::Added(object), Script::Constraint(kind), fields);
    }

    fn rule(
        &self,
        assets: &mut Assets<'_>,
        prefab: &mut Prefab,
        home: &Scope,
        node: NodeId,
        name: &str,
        rule: &Rule,
    ) -> Option<Written> {
        let plain = |sources: &[ConstraintSource]| -> Vec<Pull> {
            sources
                .iter()
                .filter_map(|source| {
                    Some(Pull {
                        node: self.node(&source.bone, home)?,
                        weight: source.weight,
                        position: Vec3::ZERO,
                        rotation: Vec3::ZERO,
                    })
                })
                .collect()
        };
        let mut own = Record::default();
        let written = match rule {
            Rule::Position {
                sources,
                axes,
                at_rest,
                offset,
                local,
                freeze_to_world,
            } => {
                own.set(VRC.position_at_rest, point(*at_rest))
                    .set(VRC.position_offset, point(*offset));
                affect(&mut own, VRC.position_axes, *axes);
                (
                    ConstraintKind::Position,
                    plain(sources),
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::Rotation {
                sources,
                axes,
                at_rest,
                offset,
                local,
                freeze_to_world,
            } => {
                turned(&mut own, *at_rest, *offset);
                affect(&mut own, VRC.rotation_axes, *axes);
                (
                    ConstraintKind::Rotation,
                    plain(sources),
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::Scale {
                sources,
                axes,
                at_rest,
                offset,
                local,
                freeze_to_world,
            } => {
                own.set(VRC.scale_at_rest, *at_rest)
                    .set(VRC.scale_offset, *offset);
                affect(&mut own, VRC.scale_axes, *axes);
                (
                    ConstraintKind::Scale,
                    plain(sources),
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::Parent {
                sources,
                position_axes,
                rotation_axes,
                position_at_rest,
                rotation_at_rest,
                local,
                freeze_to_world,
            } => {
                own.set(VRC.position_at_rest, point(*position_at_rest))
                    .set(VRC.rotation_at_rest, to_euler(*rotation_at_rest));
                affect(&mut own, VRC.position_axes, *position_axes);
                affect(&mut own, VRC.rotation_axes, *rotation_axes);
                let sources = sources
                    .iter()
                    .filter_map(|source| {
                        Some(Pull {
                            node: self.node(&source.bone, home)?,
                            weight: source.weight,
                            position: point(source.position_offset),
                            rotation: to_euler(source.rotation_offset),
                        })
                    })
                    .collect();
                (
                    ConstraintKind::Parent,
                    sources,
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::Aim {
                sources,
                axes,
                aim_axis,
                up_axis,
                world_up,
                at_rest,
                offset,
                local,
                freeze_to_world,
            } => {
                turned(&mut own, *at_rest, *offset);
                affect(&mut own, VRC.rotation_axes, *axes);
                let (kind, bone, direction) = match world_up {
                    WorldUp::Scene => (0, None, Vec3::Y),
                    WorldUp::Bone { bone } => (1, Some(bone), Vec3::Y),
                    WorldUp::BoneAxis { bone, axis } => (2, Some(bone), *axis),
                    WorldUp::Vector { direction } => (3, None, *direction),
                    WorldUp::None => (4, None, Vec3::Y),
                };
                let up = bone
                    .and_then(|bone| self.node(bone, home))
                    .map_or_else(|| UnityYaml::object(0), |node| self.transform(prefab, node));
                own.set(VRC.aim_axis, point(*aim_axis))
                    .set(VRC.up_axis, point(*up_axis))
                    .set(VRC.up_kind, kind)
                    .set(VRC.up_vector, point(direction))
                    .set(VRC.up_object, up);
                (
                    ConstraintKind::Aim,
                    plain(sources),
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::LookAt {
                sources,
                roll,
                up,
                at_rest,
                offset,
                local,
                freeze_to_world,
            } => {
                turned(&mut own, *at_rest, *offset);
                let up = up.as_ref().and_then(|bone| self.node(bone, home));
                let object = up.map(|node| self.transform(prefab, node));
                own.set(VRC.roll, *roll).set(VRC.uses_up, up.is_some()).set(
                    VRC.up_object,
                    object.unwrap_or_else(|| UnityYaml::object(0)),
                );
                (
                    ConstraintKind::LookAt,
                    plain(sources),
                    *local,
                    *freeze_to_world,
                    1.0,
                )
            }
            Rule::Roll { source, axis } => {
                let along = axis.abs();
                let most = along.max_element();
                let axes = Axes {
                    x: along.x == most,
                    y: along.x != most && along.y == most,
                    z: along.x != most && along.y != most,
                };
                assets.adapt(format!(
                    "the twist of \"{name}\" follows angles, which differ when it bends far"
                ));
                let from = self.node(source, home)?;
                self.follow(&mut own, node, from, axes);
                (
                    ConstraintKind::Rotation,
                    vec![Pull::whole(from)],
                    true,
                    false,
                    1.0,
                )
            }
            Rule::Grant {
                source,
                ratio,
                rotation: rotates,
                translation: moves,
                ..
            } => {
                if *moves || !*rotates || !(0.0..=1.0).contains(ratio) {
                    assets.lose(format!(
                        "\"{name}\" follows another bone in a way only MMD knows"
                    ));
                    if !*rotates || *ratio <= 0.0 {
                        return None;
                    }
                }
                let from = self.node(source, home)?;
                self.follow(&mut own, node, from, Axes::ALL);
                (
                    ConstraintKind::Rotation,
                    vec![Pull::whole(from)],
                    true,
                    false,
                    *ratio,
                )
            }
            Rule::Ik { .. } => {
                assets.lose("IK chains are not kept, because VRChat has its own");
                return None;
            }
        };
        let (kind, sources, local, freeze, weight) = written;
        Some(Written {
            kind,
            sources,
            local,
            freeze,
            weight,
            own,
        })
    }

    fn follow(&self, own: &mut Record, node: NodeId, from: NodeId, axes: Axes) {
        let model = &self.avatar.built.model;
        let rest = model.node(node).transform.rotation;
        let source = model.node(from).transform.rotation;
        turned(own, rest, source.inverse() * rest);
        affect(own, VRC.rotation_axes, axes);
    }

    fn warn(&self, assets: &mut Assets<'_>) {
        for node in self.swinging.intersection(&self.constrained) {
            assets.lose(format!(
                "\"{}\" swings and has a constraint, and VRChat lets only one move it",
                self.avatar.built.model.node(*node).name
            ));
        }
        if self.counts.global_colliders > GLOBAL_COLLIDER_LIMIT {
            assets.lose(format!(
                "{} colliders are offered to other people, and VRChat takes {GLOBAL_COLLIDER_LIMIT}",
                self.counts.global_colliders
            ));
        }
    }

    fn depth(&self) -> usize {
        fn deep(node: NodeId, sources: &BTreeMap<NodeId, Vec<NodeId>>, left: usize) -> usize {
            match sources.get(&node) {
                Some(from) if left > 0 => {
                    let below = from.iter().map(|node| deep(*node, sources, left - 1)).max();
                    1 + below.unwrap_or(0)
                }
                _ => 0,
            }
        }
        self.sources
            .keys()
            .map(|node| deep(*node, &self.sources, self.sources.len()))
            .max()
            .unwrap_or(0)
    }
}

struct Written {
    kind: ConstraintKind,
    sources: Vec<Pull>,
    local: bool,
    freeze: bool,
    weight: f32,
    own: Record,
}

fn tail_of(document: &Document, bone: &ElementRef) -> Option<Vec3> {
    let bones = match &bone.scope {
        Scope::Part(part) => &document.part(part)?.definition.bones,
        _ => &document.body.skeleton.bones,
    };
    bones.iter().find(|held| held.key == bone.key)?.tail
}

struct Pull {
    node: NodeId,
    weight: f32,
    position: Vec3,
    rotation: Vec3,
}

impl Pull {
    fn whole(node: NodeId) -> Pull {
        Pull {
            node,
            weight: 1.0,
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
        }
    }
}

fn turned(own: &mut Record, at_rest: Quat, offset: Quat) {
    own.set(VRC.rotation_at_rest, to_euler(at_rest))
        .set(VRC.rotation_offset, to_euler(offset));
}

fn affect(own: &mut Record, prefix: &str, axes: Axes) {
    own.set(format!("{prefix}X"), axes.x)
        .set(format!("{prefix}Y"), axes.y)
        .set(format!("{prefix}Z"), axes.z);
}

fn permission(fields: &mut Record, name: &'static str, filter: &'static str, held: Permission) {
    let allowed = match (held.myself, held.others) {
        (false, false) => 0,
        (true, true) => 1,
        _ => 2,
    };
    let mut parties = Record::default();
    parties
        .set("allowSelf", held.myself)
        .set("allowOthers", held.others)
        .set("contentTypes", EVERY_CONTENT);
    fields.set(name, allowed).set(filter, parties.into_yaml());
}

fn curve(fields: &mut Fields, name: &'static str, curve: &Curve) {
    fields.push((name.into(), curve.value.into()));
    fields.push((format!("{name}Curve").into(), keys(&curve.keys)));
}

fn keys(keys: &[CurveKey]) -> UnityYaml {
    const THIRD: f32 = 1.0 / 3.0;
    let keys = keys.iter().map(|key| {
        UnityYaml::fields([
            ("serializedVersion", 3.into()),
            ("time", key.time.into()),
            ("value", key.value.into()),
            ("inSlope", key.in_slope.into()),
            ("outSlope", key.out_slope.into()),
            ("tangentMode", 0.into()),
            ("weightedMode", 0.into()),
            ("inWeight", THIRD.into()),
            ("outWeight", THIRD.into()),
        ])
    });
    UnityYaml::fields([
        ("serializedVersion", 2.into()),
        ("m_Curve", UnityYaml::items(keys)),
        ("m_PreInfinity", 2.into()),
        ("m_PostInfinity", 2.into()),
        ("m_RotationOrder", 4.into()),
    ])
}
