use glam::{Quat, Vec3};
use rikka_mmd::{
    Pmx, PmxBlend, PmxBoneFlags, PmxDisplayTarget, PmxLimits, PmxMaterialOffset, PmxOffsets,
};
use rikka_model_core::MaterialId;
use rikka_rk3d::{
    BoneBind, BoneGroup, ConstraintStage, ElementRef, Expression, ExpressionBind, IkLimits, IkLink,
    Key, KeyMaker, MaterialBind, MaterialOperation, MaterialProperty, Names, Owner, Rule, Scope,
};

use super::Reading;
use super::faces::{category, listing};
use crate::{ENGLISH, ORDERS_IN_A_LAYER};

pub(super) fn english_names(name: &str) -> Names {
    match name.is_empty() {
        true => Names::new(),
        false => {
            let key = Key::new(ENGLISH).expect("the name is a key");
            Names::from([(key, name.to_owned())])
        }
    }
}

pub(super) fn order_of(layer: i32, index: usize) -> i32 {
    layer
        .saturating_mul(ORDERS_IN_A_LAYER)
        .saturating_add(index as i32)
}

impl Reading<'_> {
    pub(super) fn read_pmx(&mut self) {
        let model = self.model;
        let Some(source) = model.extensions.get::<Pmx>() else {
            return;
        };
        self.pmx_swings(source);
        let keys: Vec<Key> = source
            .morphs
            .iter()
            .enumerate()
            .map(|(index, morph)| {
                self.expressions
                    .make(&morph.name, &format!("expression-{}", index + 1))
            })
            .collect();
        self.pmx_expressions(source, &keys);
        self.pmx_constraints(source);
        self.pmx_groups(source);
    }

    fn pmx_groups(&mut self, source: &Pmx) {
        let mut keys = KeyMaker::new();
        let home = Scope::Owner(Owner::Body);
        let groups = source
            .display_frames
            .iter()
            .filter(|frame| !frame.special)
            .enumerate()
            .map(|(index, frame)| BoneGroup {
                key: keys.make(&frame.name, &format!("group-{}", index + 1)),
                name: frame.name.clone(),
                names: english_names(&frame.english_name),
                bones: frame
                    .targets
                    .iter()
                    .filter_map(|target| match *target {
                        PmxDisplayTarget::Bone(bone) => {
                            self.bones.node_place(source.bones.get(bone)?.node)
                        }
                        PmxDisplayTarget::Morph(_) => None,
                    })
                    .filter(|bone| bone.scope == home)
                    .collect(),
            })
            .filter(|group| !group.bones.is_empty())
            .collect();
        self.document.body.skeleton.groups = groups;
    }

    fn pmx_expressions(&mut self, source: &Pmx, keys: &[Key]) {
        for (index, morph) in source.morphs.iter().enumerate() {
            let mut expression = Expression {
                roles: vec![listing(morph.panel)],
                names: english_names(&morph.english_name),
                ..Expression::new(keys[index].clone(), morph.name.clone())
            };
            match &morph.offsets {
                PmxOffsets::Vertex | PmxOffsets::Uv { channel: 0, .. } => {
                    expression.morphs = self.morph_binds(source.root, index as u32, 1.0);
                }
                PmxOffsets::Uv { .. } => self.lose(format!(
                    "morph \"{}\" moves a further UV set, which is not kept",
                    morph.name
                )),
                PmxOffsets::Group(offsets) => {
                    expression.expressions = offsets
                        .iter()
                        .filter_map(|offset| {
                            Some(ExpressionBind {
                                expression: keys.get(offset.morph)?.clone(),
                                weight: offset.ratio,
                            })
                        })
                        .collect();
                }
                PmxOffsets::Bone(offsets) => {
                    expression.bones = offsets
                        .iter()
                        .filter_map(|offset| {
                            Some(BoneBind {
                                bone: self.bones.node_place(source.bones.get(offset.bone)?.node)?,
                                translation: offset.translation,
                                rotation: unit(offset.rotation),
                            })
                        })
                        .collect();
                }
                PmxOffsets::Material(offsets) => {
                    expression.materials = offsets
                        .iter()
                        .flat_map(|offset| self.painted(offset))
                        .collect();
                }
                PmxOffsets::Flip(_) | PmxOffsets::Impulse(_) => self.lose(format!(
                    "morph \"{}\" picks another one or pushes a body, which is not kept",
                    morph.name
                )),
            }
            let places = self.morphs.get(&(source.root, index as u32));
            let places = places.cloned().unwrap_or_default();
            self.categorize(&places, category(morph.panel));
            self.document.body.expressions.push(expression);
        }
    }

    fn painted(&self, offset: &PmxMaterialOffset) -> Vec<MaterialBind> {
        let material = match offset.material {
            Some(index) => match self.material_place(MaterialId(index as u32)) {
                Some(place) => Some(place),
                None => return Vec::new(),
            },
            None => None,
        };
        let (operation, neutral) = match offset.blend {
            PmxBlend::Multiply => (MaterialOperation::Multiply, 1.0),
            PmxBlend::Add => (MaterialOperation::Add, 0.0),
        };
        let values: [(MaterialProperty, Vec<f32>); 9] = [
            (
                MaterialProperty::BaseColor,
                offset.diffuse.to_array().into(),
            ),
            (
                MaterialProperty::SpecularColor,
                offset.specular.to_array().into(),
            ),
            (MaterialProperty::SpecularPower, vec![offset.specular_power]),
            (
                MaterialProperty::AmbientColor,
                offset.ambient.to_array().into(),
            ),
            (
                MaterialProperty::OutlineColor,
                offset.edge_color.to_array().into(),
            ),
            (MaterialProperty::OutlineWidth, vec![offset.edge_size]),
            (
                MaterialProperty::TextureTint,
                offset.texture_tint.to_array().into(),
            ),
            (
                MaterialProperty::SphereTint,
                offset.sphere_tint.to_array().into(),
            ),
            (
                MaterialProperty::ToonTint,
                offset.toon_tint.to_array().into(),
            ),
        ];
        values
            .into_iter()
            .filter(|(_, value)| value.iter().any(|value| *value != neutral))
            .map(|(property, value)| MaterialBind {
                material: material.clone(),
                property,
                operation,
                value,
            })
            .collect()
    }

    fn pmx_constraints(&mut self, source: &Pmx) {
        let index = |bone: usize| {
            source
                .bones
                .get(bone)
                .and_then(|bone| self.bones.index(bone.node))
        };
        let mut found = Vec::new();
        for (number, bone) in source.bones.iter().enumerate() {
            let Some(at) = index(number) else {
                continue;
            };
            let stage = stage_of(bone.flags);
            let order = order_of(bone.layer, number);
            let rotation = bone.flags.has(PmxBoneFlags::APPEND_ROTATE);
            let translation = bone.flags.has(PmxBoneFlags::APPEND_TRANSLATE);
            if let Some(append) = &bone.append
                && let Some(from) = index(append.parent)
                && (rotation || translation)
                && from != at
            {
                let rule = PmxRule::Grant {
                    from,
                    ratio: append.ratio,
                    rotation,
                    translation,
                    local: bone.flags.has(PmxBoneFlags::APPEND_LOCAL),
                };
                found.push((at, order, stage, rule));
            }
            if let Some(ik) = &bone.ik
                && bone.flags.has(PmxBoneFlags::IK)
                && let Some(end) = index(ik.target)
            {
                let links = ik.links.iter();
                let rule = PmxRule::Ik {
                    goal: at,
                    links: links
                        .filter_map(|link| Some((index(link.bone)?, link.limits)))
                        .collect(),
                    loops: ik.loops,
                    step: ik.limit_angle,
                };
                found.push((end, order, stage, rule));
            }
        }
        for (at, order, stage, rule) in found {
            self.add_constraint(at, order, stage, 1.0, |seen| rule.seen(seen));
        }
    }
}

pub(super) fn stage_of(flags: PmxBoneFlags) -> ConstraintStage {
    match flags.has(PmxBoneFlags::PHYSICS_AFTER) {
        true => ConstraintStage::AfterPhysics,
        false => ConstraintStage::BeforePhysics,
    }
}

enum PmxRule {
    Grant {
        from: usize,
        ratio: f32,
        rotation: bool,
        translation: bool,
        local: bool,
    },
    Ik {
        goal: usize,
        links: Vec<(usize, Option<PmxLimits>)>,
        loops: u32,
        step: f32,
    },
}

impl PmxRule {
    fn seen(self, seen: &dyn Fn(usize) -> ElementRef) -> Rule {
        match self {
            PmxRule::Grant {
                from,
                ratio,
                rotation,
                translation,
                local,
            } => Rule::Grant {
                source: seen(from),
                ratio,
                rotation,
                translation,
                local,
            },
            PmxRule::Ik {
                goal,
                links,
                loops,
                step,
            } => Rule::Ik {
                goal: seen(goal),
                links: links
                    .into_iter()
                    .map(|(link, limits)| IkLink {
                        bone: seen(link),
                        limits: limits.map(|limits| IkLimits {
                            lower: limits.lower.min(limits.upper),
                            upper: limits.upper.max(limits.lower),
                        }),
                    })
                    .collect(),
                iterations: loops,
                step_angle: step,
            },
        }
    }
}

pub(super) fn unit(rotation: Quat) -> Quat {
    match rotation.is_finite() && rotation.length_squared() > f32::MIN_POSITIVE {
        true => rotation.normalize(),
        false => Quat::IDENTITY,
    }
}

pub(super) fn direction(axis: Vec3) -> Option<Vec3> {
    axis.try_normalize()
}
