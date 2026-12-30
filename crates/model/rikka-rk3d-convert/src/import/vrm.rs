use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{FRAC_PI_2, PI};

use glam::{Quat, Vec3};
use rikka_model_core::{MaterialId, NodeId};
use rikka_rk3d::{
    Axes, Bone, Collider, ColliderShape, Constraint, ConstraintSource, ConstraintStage, ElementRef,
    Expression, Gaze, GazeBy, GazeRange, KeyMaker, License, MaterialBind, MaterialOperation,
    MaterialProperty, MorphBind, Owner, PartRef, Profile, Role, Rule, Scope, Suppression, Swing,
    SwingLimit, SwingRange, TextureBind, WorldUp,
};
use rikka_vrm::{self as vrm, ExtendedColliders, Vrm};

use super::Reading;
use super::faces::viseme;
use crate::swinging::{SpringJoint, feel_of_vrm, limit_of_vrm};

impl Reading<'_> {
    pub(super) fn read_vrm(&mut self) {
        let model = self.model;
        let Some(source) = model.extensions.get::<Vrm>() else {
            return;
        };
        if !source.meta.authors.is_empty() {
            self.document.info.authors.clone_from(&source.meta.authors);
        }
        self.document.info.license = license_of(&source.meta);
        self.vrm_expressions(source);
        self.document.body.definition.gaze = Some(gaze_of(&source.look_at));
        self.vrm_springs(source, model.extensions.get::<ExtendedColliders>());
        self.vrm_constraints(source);
    }

    pub(super) fn morph_binds(&self, node: NodeId, target: u32, weight: f32) -> Vec<MorphBind> {
        self.morphs
            .get(&(node, target))
            .into_iter()
            .flatten()
            .map(|place| MorphBind {
                morph: place.part.element(place.morph.clone()),
                weight,
            })
            .collect()
    }

    pub(super) fn material_place(&self, material: MaterialId) -> Option<ElementRef> {
        self.materials.get(&material).cloned()
    }

    fn vrm_expressions(&mut self, source: &Vrm) {
        for (index, held) in source.expressions.iter().enumerate() {
            let name = held.name.as_str();
            let key = self
                .expressions
                .make(name, &format!("expression-{}", index + 1));
            let preset = held.name.preset();
            let mut roles: Vec<Role> = preset
                .map(|preset| Role::Vrm {
                    preset: preset.name().to_owned(),
                })
                .into_iter()
                .collect();
            let sound = preset.and_then(viseme);
            roles.extend(sound.map(|sound| Role::Viseme { sound }));
            let suppression = |held: vrm::ExpressionOverride| match held {
                vrm::ExpressionOverride::None => Suppression::None,
                vrm::ExpressionOverride::Block => Suppression::Block,
                vrm::ExpressionOverride::Blend => Suppression::Blend,
            };
            let expression = Expression {
                roles,
                binary: held.is_binary,
                blink: suppression(held.override_blink),
                look_at: suppression(held.override_look_at),
                mouth: suppression(held.override_mouth),
                morphs: held
                    .morph_binds
                    .iter()
                    .flat_map(|bind| self.morph_binds(bind.node, bind.index, bind.weight))
                    .collect(),
                materials: held
                    .material_color_binds
                    .iter()
                    .filter_map(|bind| {
                        Some(MaterialBind {
                            material: Some(self.material_place(bind.material)?),
                            property: match bind.color {
                                vrm::MaterialColor::Base => MaterialProperty::BaseColor,
                                vrm::MaterialColor::Emissive => MaterialProperty::EmissiveColor,
                                vrm::MaterialColor::Shade => MaterialProperty::ShadeColor,
                                vrm::MaterialColor::Matcap => MaterialProperty::MatcapColor,
                                vrm::MaterialColor::Rim => MaterialProperty::RimColor,
                                vrm::MaterialColor::Outline => MaterialProperty::OutlineColor,
                            },
                            operation: MaterialOperation::Target,
                            value: bind.value.to_array().to_vec(),
                        })
                    })
                    .collect(),
                textures: held
                    .texture_transform_binds
                    .iter()
                    .filter_map(|bind| {
                        Some(TextureBind {
                            material: self.material_place(bind.material)?,
                            offset: bind.offset,
                            scale: bind.scale,
                        })
                    })
                    .collect(),
                ..Expression::new(key, name)
            };
            self.document.body.expressions.push(expression);
        }
    }

    pub(super) fn add_collider(&mut self, at: usize, collider: Collider) -> ElementRef {
        let place = match &self.bones.owners[at] {
            Some(part) => Scope::Part(part.clone()),
            None => Scope::Owner(Owner::Body),
        };
        let held = match &place {
            Scope::Part(part) => match self.parts.get_mut(part) {
                Some(part) => &mut part.definition.colliders,
                None => &mut self.document.body.skeleton.colliders,
            },
            _ => &mut self.document.body.skeleton.colliders,
        };
        let key = KeyMaker::with_taken(held.iter().map(|collider| &collider.key))
            .make(collider.key.as_str(), "collider");
        held.push(Collider {
            key: key.clone(),
            ..collider
        });
        ElementRef { scope: place, key }
    }

    pub(super) fn add_swing(&mut self, strands: Vec<Vec<usize>>, swing: &Swing) {
        let mut held: BTreeMap<PartRef, Vec<Vec<usize>>> = BTreeMap::new();
        for strand in strands {
            if let Some(place) = strand.first().and_then(|&first| self.part_for(first)) {
                held.entry(place).or_default().push(strand);
            }
        }
        for (place, strands) in held {
            let home = Scope::Part(place.clone());
            let near = |place: &ElementRef| match place.scope == home {
                true => ElementRef::local(place.key.clone()),
                false => place.clone(),
            };
            let mut seen: BTreeSet<usize> = BTreeSet::new();
            let strands: Vec<Vec<usize>> = strands
                .into_iter()
                .map(|strand| strand.into_iter().filter(|&at| seen.insert(at)).collect())
                .filter(|strand: &Vec<usize>| !strand.is_empty())
                .collect();
            let mut colliders: Vec<ElementRef> = Vec::new();
            for collider in swing.colliders.iter().map(near) {
                if !colliders.contains(&collider) {
                    colliders.push(collider);
                }
            }
            let strands = strands
                .iter()
                .map(|strand| strand.iter().map(|&at| self.seen(at, &home)).collect())
                .collect();
            let Some(part) = self.parts.get_mut(&place) else {
                continue;
            };
            let swings = &mut part.definition.swings;
            let key = KeyMaker::with_taken(swings.iter().map(|swing| &swing.key))
                .make(swing.key.as_str(), "swing");
            swings.push(Swing {
                key,
                strands,
                colliders,
                ..swing.clone()
            });
        }
    }

    pub(super) fn chained(&self, bones: &[usize]) -> Vec<Vec<usize>> {
        let mut chains: Vec<Vec<usize>> = Vec::new();
        for &bone in bones {
            let above = |last: usize| {
                std::iter::successors(self.bones.parent(bone), |&above| self.bones.parent(above))
                    .any(|above| above == last)
            };
            match chains.last_mut() {
                Some(chain) if chain.last().is_some_and(|&last| above(last)) => chain.push(bone),
                _ => chains.push(vec![bone]),
            }
        }
        chains
    }

    pub(super) fn end_bone(&mut self, at: usize, tail: Vec3) {
        let key = self.bones.key(at).clone();
        let bones = match &self.bones.owners[at] {
            Some(place) => match self.parts.get_mut(place) {
                Some(part) => &mut part.definition.bones,
                None => return,
            },
            None => &mut self.document.body.skeleton.bones,
        };
        if let Some(bone) = bones.iter_mut().find(|bone| bone.key == key) {
            bone.tail = Some(tail);
        }
    }

    fn vrm_springs(&mut self, source: &Vrm, extended: Option<&ExtendedColliders>) {
        let held = &source.spring_bone;
        let mut places: Vec<Option<ElementRef>> = Vec::with_capacity(held.colliders.len());
        for (index, collider) in held.colliders.iter().enumerate() {
            let Some(at) = self.bones.index(collider.node) else {
                places.push(None);
                continue;
            };
            let point = |point: Vec3| self.bones.local_point(at, point);
            let length = |length: f32| self.bones.local_length(at, length);
            let plain = match collider.shape {
                vrm::ColliderShape::Sphere { offset, radius } => ColliderShape::Sphere {
                    center: point(offset),
                    radius: length(radius),
                },
                vrm::ColliderShape::Capsule {
                    offset,
                    radius,
                    tail,
                } => ColliderShape::Capsule {
                    start: point(offset),
                    end: point(tail),
                    radius: length(radius),
                },
            };
            let (shape, inside) = match extended.and_then(|extended| extended.shape_of(index)) {
                None => (plain, false),
                Some(vrm::ExtendedShape::Sphere {
                    offset,
                    radius,
                    inside,
                }) => {
                    let shape = ColliderShape::Sphere {
                        center: point(*offset),
                        radius: length(*radius),
                    };
                    (shape, *inside)
                }
                Some(vrm::ExtendedShape::Capsule {
                    offset,
                    radius,
                    tail,
                    inside,
                }) => {
                    let shape = ColliderShape::Capsule {
                        start: point(*offset),
                        end: point(*tail),
                        radius: length(*radius),
                    };
                    (shape, *inside)
                }
                Some(vrm::ExtendedShape::Plane { offset, normal }) => {
                    let shape = ColliderShape::Plane {
                        center: point(*offset),
                        normal: *normal,
                    };
                    (shape, false)
                }
            };
            let name = self.model.node(collider.node).name.clone();
            let collider = Collider {
                key: self.bones.key(at).clone(),
                name,
                bone: match self.bones.owners[at] {
                    Some(_) => ElementRef::local(self.bones.key(at).clone()),
                    None => ElementRef::body(self.bones.key(at).clone()),
                },
                shape,
                inside,
            };
            places.push(Some(self.add_collider(at, collider)));
        }
        let mut alike: Vec<(Swing, Vec<Vec<usize>>)> = Vec::new();
        for (index, spring) in held.springs.iter().enumerate() {
            let known: Vec<(usize, &vrm::SpringJoint)> = spring
                .joints
                .iter()
                .filter_map(|joint| Some((self.bones.index(joint.node)?, joint)))
                .collect();
            let Some(&(last, _)) = known.last() else {
                continue;
            };
            if source.version == vrm::VrmVersion::Legacy {
                let origin = self.bones.position(last);
                let above = self.bones.parent(last);
                let above = above.map_or(origin + Vec3::Y, |above| self.bones.position(above));
                let along = (origin - above).normalize_or(Vec3::NEG_Y) * LEGACY_TAIL;
                let turned = self.bones.rest(last).inverse().transform_vector3(along);
                self.end_bone(last, turned);
            }
            let joints: Vec<SpringJoint> = known
                .iter()
                .map(|(at, joint)| SpringJoint {
                    radius: self.bones.local_length(*at, joint.hit_radius),
                    stiffness: joint.stiffness,
                    drag: joint.drag,
                    gravity_power: joint.gravity_power,
                    gravity_direction: joint.gravity_direction,
                    limit: joint.limit.map(swing_limit),
                })
                .collect();
            let mut lengths: Vec<f32> = known
                .windows(2)
                .map(|pair| {
                    let (one, other) = (pair[0].0, pair[1].0);
                    self.bones
                        .position(one)
                        .distance(self.bones.position(other))
                })
                .collect();
            if source.version == vrm::VrmVersion::Legacy {
                lengths.push(LEGACY_TAIL);
            }
            let swinging = &joints[..lengths.len()];
            let radii: Vec<f32> = swinging
                .iter()
                .map(|joint| joint.radius.clamp(0.0, Swing::MOST_RADIUS))
                .collect();
            let feel = feel_of_vrm(swinging, &lengths, spring.center.is_some());
            let limit = limit_of_vrm(swinging);
            let name = match spring.name.is_empty() {
                true => self.model.node(known[0].1.node).name.clone(),
                false => spring.name.clone(),
            };
            let key = KeyMaker::new().make(&name, &format!("swing-{}", index + 1));
            let colliders = spring
                .collider_groups
                .iter()
                .filter_map(|&group| held.collider_groups.get(group))
                .flat_map(|group| &group.colliders)
                .filter_map(|&collider| places.get(collider).cloned().flatten())
                .collect();
            let bones: Vec<usize> = known.iter().map(|(at, _)| *at).collect();
            let strands = self.chained(&bones);
            let swing = Swing {
                name,
                radius: Profile::through(&radii),
                limit,
                colliders,
                ..Swing::new(key, Vec::new(), feel)
            };
            let together = alike.iter_mut().find(|(other, held)| {
                let root = |strands: &[Vec<usize>]| {
                    let root = strands.first().and_then(|strand| strand.first());
                    root.and_then(|&root| self.part_for(root))
                };
                is_alike(other, &swing) && root(held) == root(&strands)
            });
            match together {
                Some((_, held)) => held.extend(strands),
                None => alike.push((swing, strands)),
            }
        }
        for (swing, strands) in alike {
            self.add_swing(strands, &swing);
        }
    }

    pub(super) fn add_constraint(
        &mut self,
        at: usize,
        order: i32,
        stage: ConstraintStage,
        weight: f32,
        rule: impl FnOnce(&dyn Fn(usize) -> ElementRef) -> Rule,
    ) {
        let home = match &self.bones.owners[at] {
            Some(part) => Scope::Part(part.clone()),
            None => Scope::Owner(Owner::Body),
        };
        let seen = |at: usize| self.seen(at, &home);
        let constraint = Constraint {
            key: self.bones.key(at).clone(),
            bone: seen(at),
            stage,
            order,
            enabled: true,
            weight,
            rule: rule(&seen),
        };
        let held = match &home {
            Scope::Part(part) => match self.parts.get_mut(part) {
                Some(part) => &mut part.definition.constraints,
                None => return,
            },
            _ => &mut self.document.body.skeleton.constraints,
        };
        let key = KeyMaker::with_taken(held.iter().map(|held| &held.key))
            .make(constraint.key.as_str(), "constraint");
        held.push(Constraint { key, ..constraint });
    }

    fn vrm_constraints(&mut self, source: &Vrm) {
        for (order, held) in source.constraints.iter().enumerate() {
            let (Some(at), Some(from)) = (
                self.bones.index(held.node),
                self.bones.index(held.constraint.source()),
            ) else {
                continue;
            };
            let rest = |at: usize| -> Quat {
                let bone: Bone = self.bones.bone(self.model, at);
                bone.rotation
            };
            let at_rest = rest(at);
            let offset = (rest(from).inverse() * at_rest).normalize();
            let only = |bone: ElementRef| vec![ConstraintSource { bone, weight: 1.0 }];
            self.add_constraint(
                at,
                order as i32,
                ConstraintStage::BeforePhysics,
                held.constraint.weight(),
                |seen| match held.constraint {
                    vrm::Constraint::Roll { axis, .. } => Rule::Roll {
                        source: seen(from),
                        axis: axis.direction(),
                    },
                    vrm::Constraint::Aim { axis, .. } => Rule::Aim {
                        sources: only(seen(from)),
                        axes: Axes::ALL,
                        aim_axis: axis.direction(),
                        up_axis: Vec3::Y,
                        world_up: WorldUp::None,
                        at_rest,
                        offset: Quat::IDENTITY,
                        local: false,
                        freeze_to_world: false,
                    },
                    vrm::Constraint::Rotation { .. } => Rule::Rotation {
                        sources: only(seen(from)),
                        axes: Axes::ALL,
                        at_rest,
                        offset,
                        local: true,
                        freeze_to_world: false,
                    },
                },
            );
        }
    }
}

fn gaze_of(look_at: &vrm::LookAt) -> Gaze {
    let range = |range: vrm::RangeMap| GazeRange {
        angle: range.input_max_degrees,
        reach: range.output_scale,
    };
    Gaze {
        by: match look_at.kind {
            vrm::LookAtKind::Bone => GazeBy::Bones,
            vrm::LookAtKind::Expression => GazeBy::Expressions,
        },
        from: look_at.offset_from_head,
        inward: range(look_at.horizontal_inner),
        outward: range(look_at.horizontal_outer),
        down: range(look_at.vertical_down),
        up: range(look_at.vertical_up),
    }
}

fn license_of(meta: &vrm::Meta) -> Option<License> {
    let may = |allowed: bool| match allowed {
        true => "allowed",
        false => "not allowed",
    };
    let mut terms = vec![
        format!("May be worn by: {:?}", meta.avatar_permission),
        format!("Commercial use: {:?}", meta.commercial_usage),
        format!("Credit: {:?}", meta.credit_notation),
        format!("Changes: {:?}", meta.modification),
        format!("Passing on: {}", may(meta.allow_redistribution)),
        format!("Violent use: {}", may(meta.allow_excessively_violent_usage)),
        format!("Sexual use: {}", may(meta.allow_excessively_sexual_usage)),
        format!(
            "Political or religious use: {}",
            may(meta.allow_political_or_religious_usage)
        ),
        format!(
            "Antisocial or hateful use: {}",
            may(meta.allow_antisocial_or_hate_usage)
        ),
    ];
    let more = [
        ("Copyright", &meta.copyright),
        ("Contact", &meta.contact),
        ("Licenses of others", &meta.third_party_licenses),
        ("Further terms", &meta.other_license_url),
    ];
    for (what, value) in more {
        if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
            terms.push(format!("{what}: {value}"));
        }
    }
    Some(License {
        name: "VRM".to_owned(),
        url: Some(meta.license_url.clone()).filter(|url| !url.is_empty()),
        terms: Some(terms.join("\n")),
    })
}

const LEGACY_TAIL: f32 = 0.07;

fn is_alike(one: &Swing, other: &Swing) -> bool {
    let near = |one: &Profile, other: &Profile| {
        [0.0, 0.5, 1.0].iter().all(|&along| {
            let (one, other) = (one.at(along), other.at(along));
            (one - other).abs() <= 0.15 * one.abs().max(other.abs())
        })
    };
    let (this, that) = (&one.feel, &other.feel);
    one.colliders == other.colliders
        && one.limit == other.limit
        && this.carried == that.carried
        && near(&one.radius, &other.radius)
        && near(&this.hertz, &that.hertz)
        && near(&this.air, &that.air)
        && near(&this.gravity, &that.gravity)
}

fn swing_limit(limit: vrm::SpringLimit) -> SwingLimit {
    SwingLimit {
        range: match limit.range {
            vrm::SpringRange::Cone { angle } => SwingRange::Cone {
                angle: Profile::from(angle.min(PI)),
            },
            vrm::SpringRange::Hinge { angle } => SwingRange::Hinge {
                angle: Profile::from(angle.min(PI)),
            },
            vrm::SpringRange::Spherical { pitch, yaw } => SwingRange::Spherical {
                pitch: Profile::from(pitch.min(PI)),
                yaw: Profile::from(yaw.min(FRAC_PI_2)),
            },
        },
        rotation: limit.rotation,
    }
}
