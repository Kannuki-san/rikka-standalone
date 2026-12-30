use std::collections::BTreeMap;

use glam::{Vec3, Vec4};
use rikka_mmd::{
    Pmx, PmxAppend, PmxBlend, PmxBone, PmxBoneFlags, PmxBoneOffset, PmxDisplayFrame,
    PmxDisplayTarget, PmxGroupOffset, PmxIk, PmxIkLink, PmxLimits, PmxMaterial, PmxMaterialOffset,
    PmxMorph, PmxOffsets, PmxPanel, PmxSpherical, PmxTail, PmxUvOffset, PmxVertices, PmxWeight,
};
use rikka_model_core::{
    INFLUENCES, Mesh as ModelMesh, MorphTarget, Repeats, Skin, Submesh, Vertices,
};
use rikka_rk3d::{
    ConstraintStage, ElementRef, Expression, ExpressionBind, FacePanel, Handle, Key, MaterialBind,
    MaterialOperation, MaterialProperty, MorphBind, Names, Owner, Part, PartRef, Role, Rule, Scope,
    Skinning, Worn,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Scene;
use super::mesh::{Surface, arranged_corners, corner_vertices};
use crate::displayed::to_displayed;
use crate::error::{Error, Result};
use crate::{ENGLISH, ORDERS_IN_A_LAYER};

const ROOT_GROUP: &str = "Root";
const FACE_GROUP: &str = "表情";

fn english(names: &Names) -> String {
    names.get(ENGLISH).cloned().unwrap_or_default()
}

#[derive(Default)]
struct Joined {
    mesh: ModelMesh,
    vertices: PmxVertices,
    runs: Vec<Run>,
    parts: Vec<JoinedPart>,
}

#[derive(Clone)]
struct Run {
    part: PartRef,
    slot: Key,
    order: i32,
}

struct JoinedPart {
    place: PartRef,
    first: u32,
    surface: Surface,
}

struct Bones {
    list: Vec<PmxBone>,
    index: FxHashMap<ElementRef, usize>,
    joints: Vec<u16>,
}

impl Scene<'_> {
    pub(super) fn add_puppet(&mut self) -> Result<()> {
        let bones = self.puppet_bones();
        let expressed = self.expressed_morphs();
        let worn: Vec<(PartRef, Worn)> = self
            .resolved
            .parts
            .iter()
            .map(|(place, worn)| (place.clone(), worn.clone()))
            .collect();
        let mut joined = Joined::default();
        for (place, worn) in worn {
            let Some(part) = self.document.part(&place) else {
                continue;
            };
            if let Some(surface) = self.surface(&place, part, &worn, &expressed) {
                self.join(&mut joined, place, part, surface, &bones);
            }
        }
        if joined.mesh.vertices.is_empty() {
            return Err(Error::NoMesh);
        }
        order_runs(&mut joined);

        let materials = joined
            .mesh
            .submeshes
            .iter()
            .map(|submesh| match submesh.material {
                Some(id) => PmxMaterial::derived(self.builder.model(), id),
                None => PmxMaterial::default(),
            })
            .collect();
        let textures: Vec<String> = self
            .builder
            .model()
            .images
            .iter()
            .map(|image| image.name.clone())
            .collect();
        let morphs = self.puppet_morphs(&mut joined, &bones);
        let info = &self.document.info;
        joined.mesh.name.clone_from(&info.name);
        let mesh = self.builder.add_mesh(joined.mesh);
        let skin = self.builder.add_skin(Skin {
            joints: bones.list.iter().map(|bone| bone.node).collect(),
            inverse_bind: bones
                .list
                .iter()
                .map(|bone| glam::Mat4::from_translation(-bone.position))
                .collect(),
            skeleton: Some(self.root),
            ..Skin::new(info.name.clone())
        });
        let root = &mut self.builder.model_mut().nodes[self.root.index()];
        root.mesh = Some(mesh);
        root.skin = Some(skin);
        root.morph_weights = vec![0.0; morphs.len()];
        let puppet = Pmx {
            name: info.name.clone(),
            root: self.root,
            mesh,
            textures,
            vertices: joined.vertices,
            materials,
            display_frames: self.groups(&bones),
            bones: bones.list,
            morphs,
            ..Pmx::default()
        };
        self.builder.extend_with(puppet);
        Ok(())
    }

    fn join(
        &mut self,
        joined: &mut Joined,
        place: PartRef,
        part: &Part,
        surface: Surface,
        bones: &Bones,
    ) {
        let first = joined.mesh.vertices.len() as u32;
        let placed = self.placed(&place, &surface);
        self.cloth
            .extend(placed.map(|placed| placed.at(self.root, first)));
        let source = &surface.source;
        let mesh = &surface.mesh;
        let count = mesh.vertices.len();
        let home = Scope::Part(place.clone());
        let attached = part
            .definition
            .attach
            .as_ref()
            .and_then(|bone| self.rig.index(&bone.resolved(&home)))
            .map_or(0, |index| bones.joints[index]);

        extend(&mut joined.mesh.vertices, &mesh.vertices, count);
        for (vertex, &point) in surface.vertex_points.iter().enumerate().take(count) {
            let point = point as usize;
            let code = source.skinning.get(point).copied().unwrap_or(0);
            let blend = Skinning::from_code(code).unwrap_or_default();
            let place = first as usize + vertex;
            let mut row: Vec<(u16, f32)> = mesh
                .vertices
                .influences(vertex)
                .into_iter()
                .flatten()
                .filter(|(_, weight)| *weight > 0.0)
                .map(|(joint, weight)| (bones.joints[joint as usize], weight))
                .collect();
            if blend == Skinning::Spherical
                && let Some(weights) = &source.weights
            {
                let own: Vec<(u16, f32)> = weights
                    .row(point)
                    .filter_map(|(joint, weight)| {
                        let joint = weights.joints[joint as usize].resolved(&home);
                        Some((bones.joints[self.rig.index(&joint)?], weight))
                    })
                    .collect();
                if own.len() == 2 {
                    row = own;
                }
            }
            if row.is_empty() {
                row.push((attached, 1.0));
            }
            joined.mesh.vertices.set_influences(place, &row);
            let spherical = source
                .spherical
                .points
                .binary_search(&source.points[point])
                .ok()
                .filter(|_| blend == Skinning::Spherical && row.len() == 2);
            joined.vertices.weights.push(match (blend, row.len()) {
                (Skinning::DualQuaternion, _) => PmxWeight::Quaternion,
                (Skinning::Spherical, _) if spherical.is_some() => PmxWeight::Spherical,
                (_, 1) => PmxWeight::One,
                (_, 2) => PmxWeight::Two,
                _ => PmxWeight::Four,
            });
            if let Some(row) = spherical {
                joined.vertices.spherical.push(PmxSpherical {
                    vertex: place as u32,
                    centre: source.spherical.centers[row],
                    radius0: source.spherical.first_radii[row],
                    radius1: source.spherical.second_radii[row],
                });
            }
            joined
                .vertices
                .edge_scales
                .push(source.outline_scale.get(point).copied().unwrap_or(1.0));
        }
        for (submesh, slot) in mesh.submeshes.iter().zip(&surface.slots) {
            let start = submesh.first_index as usize;
            let indices = &mesh.indices[start..start + submesh.index_count as usize];
            joined.mesh.submeshes.push(Submesh {
                first_index: joined.mesh.indices.len() as u32,
                ..submesh.clone()
            });
            joined
                .mesh
                .indices
                .extend(indices.iter().map(|index| index + first));
            let held = &part.definition.materials;
            joined.runs.push(Run {
                part: place.clone(),
                order: held
                    .iter()
                    .find(|held| held.key == *slot)
                    .map_or(0, |held| held.order),
                slot: slot.clone(),
            });
        }
        joined.parts.push(JoinedPart {
            place,
            first,
            surface,
        });
    }

    fn groups(&self, bones: &Bones) -> Vec<PmxDisplayFrame> {
        let home = Scope::Owner(Owner::Body);
        let bone_targets = |held: &[ElementRef]| {
            held.iter()
                .filter_map(|bone| bones.index.get(&bone.resolved(&home)).copied())
                .map(PmxDisplayTarget::Bone)
                .collect()
        };
        let body = &self.document.body;
        let special = [
            PmxDisplayFrame {
                name: ROOT_GROUP.to_owned(),
                special: true,
                targets: (!bones.list.is_empty())
                    .then_some(PmxDisplayTarget::Bone(0))
                    .into_iter()
                    .collect(),
                ..PmxDisplayFrame::default()
            },
            PmxDisplayFrame {
                name: FACE_GROUP.to_owned(),
                special: true,
                targets: (0..body.expressions.len())
                    .map(PmxDisplayTarget::Morph)
                    .collect(),
                ..PmxDisplayFrame::default()
            },
        ];
        let groups = body.skeleton.groups.iter().map(|group| PmxDisplayFrame {
            name: group.name.clone(),
            english_name: english(&group.names),
            special: false,
            targets: bone_targets(&group.bones),
        });
        special.into_iter().chain(groups).collect()
    }

    fn puppet_bones(&self) -> Bones {
        let mut order: Vec<usize> = (0..self.rig.len()).collect();
        order.sort_by_key(|&index| {
            let bone = self.rig.bone(index);
            (bone.stage, bone.order)
        });
        let mut places = vec![0usize; order.len()];
        for (place, &index) in order.iter().enumerate() {
            places[index] = place;
        }
        let mut list: Vec<PmxBone> = order
            .iter()
            .map(|&index| self.puppet_bone(index, &places))
            .collect();
        for (home, constraint) in self.constraints() {
            self.constrain(&mut list, &places, &home, &constraint);
        }
        Bones {
            index: (0..self.rig.len())
                .map(|index| (self.rig.place(index).clone(), places[index]))
                .collect(),
            list,
            joints: places.iter().map(|&place| place as u16).collect(),
        }
    }

    fn puppet_bone(&self, index: usize, places: &[usize]) -> PmxBone {
        let source = self.rig.bone(index);
        let turn = self.rig.axes(index);
        let handle = source.handle.clone().unwrap_or_default();
        let Handle {
            turns,
            moves,
            shown,
            used,
            axis,
            local_axes,
        } = handle;
        let mut flags = PmxBoneFlags::default();
        for (flag, is_set) in [
            (PmxBoneFlags::ROTATABLE, turns),
            (PmxBoneFlags::TRANSLATABLE, moves),
            (PmxBoneFlags::VISIBLE, shown),
            (PmxBoneFlags::OPERABLE, used),
            (
                PmxBoneFlags::PHYSICS_AFTER,
                source.stage == ConstraintStage::AfterPhysics,
            ),
            (PmxBoneFlags::FIXED_AXIS, axis.is_some()),
            (PmxBoneFlags::LOCAL_AXES, local_axes.is_some()),
        ] {
            flags.set(flag, is_set);
        }
        let tail = match (source.tail, self.rig.children(index).next()) {
            (Some(tail), _) => PmxTail::Offset(turn * tail),
            (None, Some(child)) => {
                flags.set(PmxBoneFlags::TAIL_IS_BONE, true);
                PmxTail::Bone(Some(places[child]))
            }
            (None, None) => PmxTail::Offset(Vec3::ZERO),
        };
        PmxBone {
            name: source.name.clone(),
            english_name: english(&source.names),
            node: self.bones[index],
            position: self.rig.position(index),
            parent: self.rig.parent(index).map(|parent| places[parent]),
            layer: source.order.div_euclid(ORDERS_IN_A_LAYER),
            flags,
            tail,
            fixed_axis: axis.map(|axis| turn * axis),
            local_axes: local_axes.map(|[x, z]| (turn * x, turn * z)),
            ..PmxBone::default()
        }
    }

    fn constrain(
        &self,
        list: &mut [PmxBone],
        places: &[usize],
        home: &Scope,
        constraint: &rikka_rk3d::Constraint,
    ) {
        let place = |bone: &ElementRef| {
            self.rig
                .index(&bone.resolved(home))
                .map(|index| places[index])
        };
        let Some(own) = place(&constraint.bone) else {
            return;
        };
        let mut append = |source: &ElementRef, ratio: f32, rotates, moves, is_local| {
            if let Some(parent) = place(source) {
                let bone = &mut list[own];
                bone.append = Some(PmxAppend { parent, ratio });
                bone.flags.set(PmxBoneFlags::APPEND_ROTATE, rotates);
                bone.flags.set(PmxBoneFlags::APPEND_TRANSLATE, moves);
                bone.flags.set(PmxBoneFlags::APPEND_LOCAL, is_local);
            }
        };
        match &constraint.rule {
            Rule::Grant {
                source,
                ratio,
                rotation,
                translation,
                local,
            } => {
                let share = ratio * constraint.weight;
                append(source, share, *rotation, *translation, *local);
            }
            Rule::Rotation { sources, .. } if sources.len() == 1 => {
                append(&sources[0].bone, constraint.weight, true, false, false);
            }
            Rule::Roll { source, .. } => append(source, constraint.weight, true, false, false),
            Rule::Ik {
                goal,
                links,
                iterations,
                step_angle,
            } => {
                let Some(goal) = place(goal) else {
                    return;
                };
                let links = links
                    .iter()
                    .filter_map(|link| {
                        Some(PmxIkLink {
                            bone: place(&link.bone)?,
                            limits: link.limits.map(|limits| PmxLimits {
                                lower: limits.lower,
                                upper: limits.upper,
                            }),
                        })
                    })
                    .collect();
                let bone = &mut list[goal];
                bone.flags.set(PmxBoneFlags::IK, true);
                bone.ik = Some(PmxIk {
                    target: own,
                    loops: *iterations,
                    limit_angle: *step_angle,
                    links,
                });
            }
            _ => {}
        }
    }

    fn puppet_morphs(&mut self, joined: &mut Joined, bones: &Bones) -> Vec<PmxMorph> {
        let expressions = &self.document.body.expressions;
        let index: FxHashMap<&Key, usize> = expressions
            .iter()
            .enumerate()
            .map(|(index, expression)| (&expression.key, index))
            .collect();
        let mut morphs = Vec::with_capacity(expressions.len());
        let mut helpers: Vec<(PmxMorph, MorphTarget)> = Vec::new();
        for expression in expressions {
            let name = &expression.name;
            let mut kinds = self.offsets(joined, expression, bones, &index);
            let (offsets, mut target) = match kinds.len() {
                0 => (PmxOffsets::Vertex, MorphTarget::default()),
                1 => kinds.remove(0),
                _ => {
                    let mut group = Vec::new();
                    for (at, (offsets, target)) in kinds.into_iter().enumerate() {
                        if let PmxOffsets::Group(included) = offsets {
                            group.extend(included);
                            continue;
                        }
                        group.push(PmxGroupOffset {
                            morph: expressions.len() + helpers.len(),
                            ratio: 1.0,
                        });
                        let helper = PmxMorph {
                            name: format!("{name}+{at}"),
                            english_name: String::new(),
                            panel: PmxPanel::Hidden,
                            offsets,
                        };
                        helpers.push((helper, target));
                    }
                    (PmxOffsets::Group(group), MorphTarget::default())
                }
            };
            target.name.clone_from(name);
            morphs.push(PmxMorph {
                name: name.clone(),
                english_name: english(&expression.names),
                panel: panel_of(expression),
                offsets,
            });
            joined.mesh.morph_targets.push(target);
        }
        for (morph, target) in helpers {
            morphs.push(morph);
            joined.mesh.morph_targets.push(target);
        }
        morphs
    }

    fn offsets(
        &mut self,
        joined: &Joined,
        expression: &Expression,
        bones: &Bones,
        index: &FxHashMap<&Key, usize>,
    ) -> Vec<(PmxOffsets, MorphTarget)> {
        let home = Scope::Owner(Owner::Body);
        let mut kinds = Vec::new();
        let mut add = |offsets: PmxOffsets| kinds.push((offsets, MorphTarget::default()));
        let groups = group(&expression.expressions, index);
        if !groups.is_empty() {
            add(PmxOffsets::Group(groups));
        }
        let moved: Vec<PmxBoneOffset> = expression
            .bones
            .iter()
            .filter_map(|bind| {
                let place = bind.bone.resolved(&home);
                let rig = self.rig.index(&place)?;
                let turn = self.rig.axes(rig);
                Some(PmxBoneOffset {
                    bone: *bones.index.get(&place)?,
                    translation: self.rig.parent_axes(rig) * bind.translation,
                    rotation: turn * bind.rotation * turn.inverse(),
                })
            })
            .collect();
        if !moved.is_empty() {
            add(PmxOffsets::Bone(moved));
        }
        let painted = self.material_offsets(joined, expression);
        if !painted.is_empty() {
            add(PmxOffsets::Material(painted));
        }
        let uvs = uv_offsets(joined, &expression.morphs);
        if !uvs.is_empty() {
            add(PmxOffsets::Uv {
                channel: 0,
                offsets: uvs,
            });
        }
        let target = vertex_offsets(joined, &expression.morphs);
        if !target.vertices.is_empty() {
            kinds.push((PmxOffsets::Vertex, target));
        }
        if !expression.textures.is_empty() {
            self.lose(format!(
                "expression \"{}\" moves a texture, which does not show on models with IK",
                expression.name
            ));
        }
        kinds
    }

    fn material_offsets(
        &mut self,
        joined: &Joined,
        expression: &Expression,
    ) -> Vec<PmxMaterialOffset> {
        let home = Scope::Owner(Owner::Body);
        let mut result: Vec<PmxMaterialOffset> = Vec::new();
        for bind in &expression.materials {
            let runs: Vec<Option<usize>> = match &bind.material {
                None => vec![None],
                Some(material) => {
                    let material = material.resolved(&home);
                    let shows = |run: &Run| {
                        let worn = self.resolved.parts.get(&run.part);
                        worn.and_then(|worn| worn.materials.get(&run.slot)) == Some(&material)
                    };
                    (0..joined.runs.len())
                        .filter(|&run| shows(&joined.runs[run]))
                        .map(Some)
                        .collect()
                }
            };
            for run in runs {
                let base = run
                    .and_then(|run| joined.mesh.submeshes[run].material)
                    .map(|id| self.builder.model().material(id).base_color);
                let Some((blend, value)) = blended(bind, base) else {
                    self.lose(format!(
                        "expression \"{}\" changes {:?}, which does not show on models with IK",
                        expression.name, bind.property
                    ));
                    continue;
                };
                let known = result
                    .iter()
                    .position(|held| held.material == run && held.blend == blend);
                let place = known.unwrap_or_else(|| {
                    result.push(neutral(run, blend));
                    result.len() - 1
                });
                paint(&mut result[place], bind.property, value);
            }
        }
        result
    }
}

fn order_runs(joined: &mut Joined) {
    let mut order: Vec<usize> = (0..joined.runs.len()).collect();
    order.sort_by_key(|&run| joined.runs[run].order);
    let mut indices = Vec::with_capacity(joined.mesh.indices.len());
    let mut submeshes = Vec::with_capacity(order.len());
    for &run in &order {
        let submesh = &joined.mesh.submeshes[run];
        let start = submesh.first_index as usize;
        submeshes.push(Submesh {
            first_index: indices.len() as u32,
            ..submesh.clone()
        });
        indices
            .extend_from_slice(&joined.mesh.indices[start..start + submesh.index_count as usize]);
    }
    joined.runs = order.iter().map(|&run| joined.runs[run].clone()).collect();
    joined.mesh.indices = indices;
    joined.mesh.submeshes = submeshes;
}

fn extend(into: &mut Vertices, from: &Vertices, count: usize) {
    let before = into.positions.len();
    fn fill<T: Copy>(into: &mut Vec<T>, from: &[T], before: usize, count: usize, default: T) {
        if into.is_empty() && from.is_empty() {
            return;
        }
        into.resize(before, default);
        into.extend_from_slice(from);
        into.resize(before + count, default);
    }
    fill(&mut into.normals, &from.normals, before, count, Vec3::Y);
    fill(&mut into.tangents, &from.tangents, before, count, Vec4::X);
    fill(&mut into.uvs, &from.uvs, before, count, glam::Vec2::ZERO);
    fill(&mut into.colors, &from.colors, before, count, [255; 4]);
    into.positions.extend_from_slice(&from.positions);
    into.joints.resize(before + count, [0; INFLUENCES]);
    into.weights.resize(before + count, Vec4::ZERO);
}

fn group(binds: &[ExpressionBind], index: &FxHashMap<&Key, usize>) -> Vec<PmxGroupOffset> {
    binds
        .iter()
        .filter_map(|bind| {
            Some(PmxGroupOffset {
                morph: *index.get(&bind.expression)?,
                ratio: bind.weight,
            })
        })
        .collect()
}

fn blended(bind: &MaterialBind, base: Option<Vec4>) -> Option<(PmxBlend, Vec4)> {
    let value = |at: usize| bind.value.get(at).copied().unwrap_or(0.0);
    let value = Vec4::new(value(0), value(1), value(2), value(3));
    match (bind.operation, bind.property) {
        (_, MaterialProperty::ShadeColor)
        | (_, MaterialProperty::MatcapColor)
        | (_, MaterialProperty::RimColor)
        | (_, MaterialProperty::EmissiveColor) => None,
        (MaterialOperation::Multiply, _) => Some((PmxBlend::Multiply, value)),
        (MaterialOperation::Add, _) => Some((PmxBlend::Add, value)),
        (MaterialOperation::Target, MaterialProperty::BaseColor) => {
            Some((PmxBlend::Add, to_displayed(value) - to_displayed(base?)))
        }
        (MaterialOperation::Target, _) => None,
    }
}

fn neutral(material: Option<usize>, blend: PmxBlend) -> PmxMaterialOffset {
    let value = match blend {
        PmxBlend::Multiply => 1.0,
        PmxBlend::Add => 0.0,
    };
    PmxMaterialOffset {
        material,
        blend,
        diffuse: Vec4::splat(value),
        specular: Vec3::splat(value),
        specular_power: value,
        ambient: Vec3::splat(value),
        edge_color: Vec4::splat(value),
        edge_size: value,
        texture_tint: Vec4::splat(value),
        sphere_tint: Vec4::splat(value),
        toon_tint: Vec4::splat(value),
    }
}

fn paint(offset: &mut PmxMaterialOffset, property: MaterialProperty, value: Vec4) {
    match property {
        MaterialProperty::BaseColor => offset.diffuse = value,
        MaterialProperty::SpecularColor => offset.specular = value.truncate(),
        MaterialProperty::SpecularPower => offset.specular_power = value.x,
        MaterialProperty::AmbientColor => offset.ambient = value.truncate(),
        MaterialProperty::OutlineColor => offset.edge_color = value,
        MaterialProperty::OutlineWidth => offset.edge_size = value.x,
        MaterialProperty::TextureTint => offset.texture_tint = value,
        MaterialProperty::SphereTint => offset.sphere_tint = value,
        MaterialProperty::ToonTint => offset.toon_tint = value,
        MaterialProperty::EmissiveColor
        | MaterialProperty::ShadeColor
        | MaterialProperty::MatcapColor
        | MaterialProperty::RimColor => {}
    }
}

fn bound<'j>(
    joined: &'j Joined,
    binds: &'j [MorphBind],
) -> impl Iterator<Item = (&'j JoinedPart, usize, f32)> {
    let home = Scope::Owner(Owner::Body);
    binds.iter().filter_map(move |bind| {
        let morph = bind.morph.resolved(&home);
        let Scope::Part(place) = &morph.scope else {
            return None;
        };
        let part = joined.parts.iter().find(|part| part.place == *place)?;
        let morphs = &part.surface.source.morphs;
        let index = morphs.iter().position(|held| held.key == morph.key)?;
        Some((part, index, bind.weight))
    })
}

fn vertex_offsets(joined: &Joined, binds: &[MorphBind]) -> MorphTarget {
    let mut target = MorphTarget::default();
    for (part, index, weight) in bound(joined, binds) {
        let source = &part.surface.mesh.morph_targets[index];
        for (vertex, delta) in source.vertices.iter().zip(&source.positions) {
            if *delta != Vec3::ZERO {
                target.push(vertex + part.first, *delta * weight, None);
            }
        }
    }
    target.merge(Repeats::Sum);
    target
}

fn uv_offsets(joined: &Joined, binds: &[MorphBind]) -> Vec<PmxUvOffset> {
    let mut found: BTreeMap<u32, Vec4> = BTreeMap::new();
    for (part, index, weight) in bound(joined, binds) {
        let source = &part.surface.source;
        let Some(map) = source.uv_maps.first() else {
            continue;
        };
        let Some(deltas) = source.morphs[index].shape.uvs.get(&map.key) else {
            continue;
        };
        let moved: FxHashMap<_, _> = deltas
            .corners
            .iter()
            .copied()
            .zip(deltas.values.iter().copied())
            .collect();
        let ids = arranged_corners(source, &source.drawn_faces());
        let vertices = corner_vertices(&part.surface.mesh.polygons);
        let mut seen: FxHashSet<u32> = FxHashSet::default();
        for (id, &vertex) in ids.iter().zip(vertices) {
            if let Some(delta) = moved.get(id)
                && seen.insert(vertex)
            {
                *found.entry(part.first + vertex).or_insert(Vec4::ZERO) +=
                    Vec4::new(delta.x, -delta.y, 0.0, 0.0) * weight;
            }
        }
    }
    found
        .into_iter()
        .map(|(vertex, offset)| PmxUvOffset { vertex, offset })
        .collect()
}

fn panel_of(expression: &Expression) -> PmxPanel {
    let panel = expression.roles.iter().find_map(|role| match role {
        Role::Panel { panel } => Some(*panel),
        _ => None,
    });
    match panel {
        Some(FacePanel::Eyebrow) => PmxPanel::Eyebrow,
        Some(FacePanel::Eye) => PmxPanel::Eye,
        Some(FacePanel::Mouth) => PmxPanel::Mouth,
        Some(FacePanel::Hidden) => PmxPanel::Hidden,
        Some(FacePanel::Other) | None => PmxPanel::Other,
    }
}
