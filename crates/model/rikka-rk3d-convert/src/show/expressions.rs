use glam::{Vec3, Vec4};
use rikka_model_core::Humanoid;
use rikka_rk3d::{
    Constraint, ElementRef, Expression, Gaze, GazeBy, GazeRange, Key, MaterialOperation,
    MaterialProperty, OwnView, Owner, Role, Rule, Scope, Suppression, Viseme,
};
use rikka_vrm as vrm;
use rustc_hash::FxHashMap;

use super::Scene;
use crate::displayed::{to_displayed, to_linear};
use crate::rights::{describe, first_person_of};

const STRAIGHT: f32 = 0.999;

impl Scene<'_> {
    pub(super) fn add_avatar(&mut self) {
        let is_character = self.document.info.kind == rikka_rk3d::ModelKind::Character;
        let humanoid = self.humanoid();
        if !is_character && humanoid.is_empty() && self.document.body.expressions.is_empty() {
            return;
        }
        let gaze = self.document.body.definition.gaze;
        let mut meta = vrm::Meta {
            name: self.document.info.name.clone(),
            ..vrm::Meta::default()
        };
        describe(self.rights.clone(), &mut meta);
        let avatar = vrm::Vrm {
            version: vrm::VrmVersion::V1,
            meta,
            humanoid,
            first_person: self.first_person(),
            look_at: gaze.map_or_else(vrm::LookAt::default, looking),
            expressions: self.avatar_expressions(),
            spring_bone: vrm::SpringBone::default(),
            constraints: self.avatar_constraints(),
        };
        self.builder.extend_with(avatar);
    }

    fn first_person(&self) -> Vec<vrm::MeshAnnotation> {
        self.shown
            .iter()
            .filter_map(|(place, shown)| {
                let view = self.document.part(place)?.definition.own_view;
                (view != OwnView::Auto).then(|| vrm::MeshAnnotation {
                    node: shown.node,
                    kind: first_person_of(view),
                })
            })
            .collect()
    }

    fn humanoid(&self) -> Humanoid {
        let mut humanoid = Humanoid::default();
        for index in 0..self.rig.len() {
            if let Some(human) = self.rig.bone(index).human {
                humanoid.set_bone(human, Some(self.bones[index]));
            }
        }
        humanoid
    }

    fn avatar_expressions(&mut self) -> Vec<vrm::Expression> {
        let document = self.document;
        let expressions = &document.body.expressions;
        let names = expression_names(expressions);
        let mut result = Vec::with_capacity(expressions.len());
        for expression in expressions {
            let mut described = vrm::Expression::new(names[&expression.key].clone());
            described.is_binary = expression.binary;
            described.override_blink = override_of(expression.blink);
            described.override_look_at = override_of(expression.look_at);
            described.override_mouth = override_of(expression.mouth);
            for (held, weight) in included(expressions, expression) {
                self.bind(&mut described, held, weight);
            }
            result.push(described);
        }
        result
    }

    fn bind(&mut self, described: &mut vrm::Expression, held: &Expression, weight: f32) {
        let home = Scope::Owner(Owner::Body);
        for bind in &held.morphs {
            let morph = bind.morph.resolved(&home);
            let Scope::Part(part) = &morph.scope else {
                continue;
            };
            let place = self
                .shown
                .get(part)
                .and_then(|shown| Some((shown.node, *shown.morphs.get(&morph.key)?)));
            if let Some((node, index)) = place {
                let weight = weight * bind.weight;
                match described
                    .morph_binds
                    .iter_mut()
                    .find(|held| (held.node, held.index) == (node, index))
                {
                    Some(held) => held.weight += weight,
                    None => described.morph_binds.push(vrm::MorphBind {
                        node,
                        index,
                        weight,
                    }),
                }
            }
        }
        for bind in &held.materials {
            let Some(color) = color_of(bind.property) else {
                self.lose(format!(
                    "expression \"{}\" changes {:?}, which only shows on models with IK",
                    held.name, bind.property
                ));
                continue;
            };
            let targets = match &bind.material {
                Some(material) => vec![material.resolved(&home)],
                None => self.materials.keys().cloned().collect(),
            };
            for id in targets
                .iter()
                .filter_map(|material| self.materials.get(material).copied())
            {
                let value = |at: usize| bind.value.get(at).copied().unwrap_or(1.0);
                let target = Vec4::new(value(0), value(1), value(2), value(3));
                let base = color_value(self.builder.model().material(id), color);
                let end = match bind.operation {
                    MaterialOperation::Target => target,
                    MaterialOperation::Multiply => to_linear(to_displayed(base) * target),
                    MaterialOperation::Add => to_linear(to_displayed(base) + target),
                };
                described.material_color_binds.push(vrm::MaterialColorBind {
                    material: id,
                    color,
                    value: base.lerp(end, weight),
                });
            }
        }
        for bind in &held.textures {
            if let Some(&material) = self.materials.get(&bind.material.resolved(&home)) {
                described
                    .texture_transform_binds
                    .push(vrm::TextureTransformBind {
                        material,
                        scale: bind.scale,
                        offset: bind.offset,
                    });
            }
        }
        if !held.bones.is_empty() {
            self.lose(format!(
                "expression \"{}\" moves bones, which only shows on models with IK",
                held.name
            ));
        }
    }

    pub(super) fn constraints(&self) -> Vec<(Scope, Constraint)> {
        let body = Scope::Owner(Owner::Body);
        let mut all: Vec<(Scope, Constraint)> = self
            .document
            .body
            .skeleton
            .constraints
            .iter()
            .map(|constraint| (body.clone(), constraint.clone()))
            .collect();
        for place in self.resolved.parts.keys() {
            if let Some(part) = self.document.part(place) {
                let home = Scope::Part(place.clone());
                let constraints = &part.definition.constraints;
                all.extend(constraints.iter().map(|held| (home.clone(), held.clone())));
            }
        }
        all.retain(|(_, constraint)| constraint.enabled && constraint.weight > 0.0);
        all.sort_by_key(|(_, constraint)| (constraint.stage, constraint.order));
        all
    }

    fn avatar_constraints(&mut self) -> Vec<vrm::NodeConstraint> {
        let mut result = Vec::new();
        for (home, constraint) in self.constraints() {
            let Some(node) = self.bone(&constraint.bone.resolved(&home)) else {
                continue;
            };
            match self.avatar_constraint(&home, &constraint) {
                Some(constraint) => result.push(vrm::NodeConstraint { node, constraint }),
                None => self.lose(format!("constraint \"{}\" is not shown", constraint.key)),
            }
        }
        result
    }

    fn avatar_constraint(&self, home: &Scope, constraint: &Constraint) -> Option<vrm::Constraint> {
        let source = |bone: &ElementRef| self.bone(&bone.resolved(home));
        let weight = constraint.weight;
        match &constraint.rule {
            Rule::Roll { source: bone, axis } => Some(vrm::Constraint::Roll {
                source: source(bone)?,
                axis: roll_axis(*axis)?,
                weight,
            }),
            Rule::Aim {
                sources, aim_axis, ..
            } => {
                let [only] = &sources[..] else {
                    return None;
                };
                Some(vrm::Constraint::Aim {
                    source: source(&only.bone)?,
                    axis: aim_axis_of(*aim_axis)?,
                    weight,
                })
            }
            Rule::Rotation {
                sources,
                axes,
                offset,
                ..
            } => {
                let [only] = &sources[..] else {
                    return None;
                };
                let is_plain = *axes == rikka_rk3d::Axes::ALL && offset.is_near_identity();
                is_plain.then_some(vrm::Constraint::Rotation {
                    source: source(&only.bone)?,
                    weight,
                })
            }
            _ => None,
        }
    }
}

fn looking(gaze: Gaze) -> vrm::LookAt {
    let range = |range: GazeRange| vrm::RangeMap::new(range.angle, range.reach);
    vrm::LookAt {
        offset_from_head: gaze.from,
        kind: match gaze.by {
            GazeBy::Bones => vrm::LookAtKind::Bone,
            GazeBy::Expressions => vrm::LookAtKind::Expression,
        },
        horizontal_inner: range(gaze.inward),
        horizontal_outer: range(gaze.outward),
        vertical_down: range(gaze.down),
        vertical_up: range(gaze.up),
    }
}

fn override_of(suppression: Suppression) -> vrm::ExpressionOverride {
    match suppression {
        Suppression::None => vrm::ExpressionOverride::None,
        Suppression::Block => vrm::ExpressionOverride::Block,
        Suppression::Blend => vrm::ExpressionOverride::Blend,
    }
}

fn expression_names(expressions: &[Expression]) -> FxHashMap<Key, vrm::ExpressionName> {
    let preset_of = |expression: &Expression, by_viseme: bool| {
        expression.roles.iter().find_map(|role| match role {
            Role::Vrm { preset } if !by_viseme => vrm::ExpressionPreset::from_name(preset),
            Role::Viseme { sound } if by_viseme => match sound {
                Viseme::Aa => Some(vrm::ExpressionPreset::Aa),
                Viseme::Ih => Some(vrm::ExpressionPreset::Ih),
                Viseme::Ou => Some(vrm::ExpressionPreset::Ou),
                Viseme::E => Some(vrm::ExpressionPreset::Ee),
                Viseme::Oh => Some(vrm::ExpressionPreset::Oh),
                _ => None,
            },
            _ => None,
        })
    };
    let mut names: FxHashMap<Key, vrm::ExpressionName> = FxHashMap::default();
    for by_viseme in [false, true] {
        for expression in expressions {
            if names.contains_key(&expression.key) {
                continue;
            }
            if let Some(preset) = preset_of(expression, by_viseme)
                && !names.values().any(|name| name.preset() == Some(preset))
            {
                names.insert(expression.key.clone(), preset.into());
            }
        }
    }
    for expression in expressions {
        let taken = |name: &str, names: &FxHashMap<Key, vrm::ExpressionName>| {
            names.values().any(|held| held.as_str() == name)
        };
        if !names.contains_key(&expression.key) {
            let name = match expression.name.is_empty() || taken(&expression.name, &names) {
                true => expression.key.to_string(),
                false => expression.name.clone(),
            };
            names.insert(expression.key.clone(), vrm::ExpressionName::Custom(name));
        }
    }
    names
}

fn included<'e>(
    expressions: &'e [Expression],
    whole: &'e Expression,
) -> Vec<(&'e Expression, f32)> {
    let mut found = Vec::new();
    let mut waiting = vec![(whole, 1.0, 0)];
    while let Some((expression, weight, depth)) = waiting.pop() {
        found.push((expression, weight));
        if depth > expressions.len() {
            break;
        }
        for bind in &expression.expressions {
            if let Some(held) = expressions.iter().find(|held| held.key == bind.expression) {
                waiting.push((held, weight * bind.weight, depth + 1));
            }
        }
    }
    found
}

fn color_of(property: MaterialProperty) -> Option<vrm::MaterialColor> {
    Some(match property {
        MaterialProperty::BaseColor => vrm::MaterialColor::Base,
        MaterialProperty::EmissiveColor => vrm::MaterialColor::Emissive,
        MaterialProperty::ShadeColor => vrm::MaterialColor::Shade,
        MaterialProperty::MatcapColor => vrm::MaterialColor::Matcap,
        MaterialProperty::RimColor => vrm::MaterialColor::Rim,
        MaterialProperty::OutlineColor => vrm::MaterialColor::Outline,
        _ => return None,
    })
}

fn color_value(material: &rikka_model_core::Material, color: vrm::MaterialColor) -> Vec4 {
    let toon = |pick: fn(&rikka_model_core::Toon) -> Vec3| match &material.shading {
        rikka_model_core::Shading::Toon(toon) => pick(toon).extend(1.0),
        rikka_model_core::Shading::Pbr(_) | rikka_model_core::Shading::Unlit(_) => Vec4::ONE,
    };
    match color {
        vrm::MaterialColor::Base => material.base_color,
        vrm::MaterialColor::Emissive => material.emissive.extend(1.0),
        vrm::MaterialColor::Shade => toon(|toon| toon.shade_color),
        vrm::MaterialColor::Matcap => toon(|toon| toon.matcap_color),
        vrm::MaterialColor::Rim => toon(|toon| toon.rim_color),
        vrm::MaterialColor::Outline => toon(|toon| toon.outline.color),
    }
}

fn roll_axis(axis: Vec3) -> Option<vrm::RollAxis> {
    [vrm::RollAxis::X, vrm::RollAxis::Y, vrm::RollAxis::Z]
        .into_iter()
        .find(|known| known.direction().dot(axis).abs() > STRAIGHT)
}

fn aim_axis_of(axis: Vec3) -> Option<vrm::AimAxis> {
    [
        vrm::AimAxis::PositiveX,
        vrm::AimAxis::NegativeX,
        vrm::AimAxis::PositiveY,
        vrm::AimAxis::NegativeY,
        vrm::AimAxis::PositiveZ,
        vrm::AimAxis::NegativeZ,
    ]
    .into_iter()
    .find(|known| known.direction().dot(axis.normalize_or_zero()) > STRAIGHT)
}
