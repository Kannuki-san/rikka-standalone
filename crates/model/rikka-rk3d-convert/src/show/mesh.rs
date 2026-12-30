use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

use glam::Vec3;
use rikka_model_core::{
    MaterialId, Mesh as ModelMesh, MorphTarget, Node, NodeId, Polygons, Repeats, SkinId,
};
use rikka_polymesh::{ColorSource, ToMesh};
use rikka_rk3d::{
    CornerDeltas, CornerId, ElementRef, Key, Mesh, Morph, MorphShape, OwnView, Owner, Part,
    PartRef, Scope, Worn,
};
use rustc_hash::FxHashMap;

use super::Scene;
use super::morphs::{Fixed, fix_morphs};

#[derive(Clone, Debug)]
pub(crate) struct Shown {
    pub(crate) node: NodeId,
    pub(crate) morphs: BTreeMap<Key, u32>,
}

pub(crate) struct Surface {
    pub(crate) mesh: ModelMesh,
    pub(crate) source: Mesh,
    pub(crate) slots: Vec<Key>,
    pub(crate) vertex_points: Vec<u32>,
}

impl Scene<'_> {
    pub(super) fn add_meshes(&mut self, skin: Option<SkinId>) {
        let expressed = self.expressed_morphs();
        let worn: Vec<(PartRef, Worn)> = self
            .resolved
            .parts
            .iter()
            .map(|(place, worn)| (place.clone(), worn.clone()))
            .collect();
        for (place, worn) in worn {
            let Some(part) = self.document.part(&place) else {
                continue;
            };
            let Some(surface) = self.surface(&place, part, &worn, &expressed) else {
                continue;
            };
            let morphs: BTreeMap<Key, u32> = surface
                .source
                .morphs
                .iter()
                .enumerate()
                .map(|(index, morph)| (morph.key.clone(), index as u32))
                .collect();
            let weights: Vec<f32> = surface
                .source
                .morphs
                .iter()
                .map(|morph| {
                    let element = place.element(morph.key.clone());
                    self.resolved.morphs.get(&element).copied().unwrap_or(0.0)
                })
                .collect();
            let is_skinned = surface.mesh.vertices.is_skinned();
            let placed = self.placed(&place, &surface);
            let mesh = self.builder.add_mesh(surface.mesh);
            let mut node = Node::new(part.definition.name.clone())
                .mesh(mesh)
                .morph_weights(weights);
            node.parent = Some(self.root);
            let home = Scope::Part(place.clone());
            let attached = part
                .definition
                .attach
                .as_ref()
                .and_then(|bone| self.rig.index(&bone.resolved(&home)));
            match (is_skinned, attached) {
                (true, _) => node.skin = skin,
                (false, Some(bone)) => {
                    node.parent = Some(self.bones[bone]);
                    let back = self.rig.rest(bone).inverse();
                    node.transform = rikka_model_core::Transform::from_matrix(back);
                }
                (false, None) => {}
            }
            let node = self.builder.add_node(node);
            self.cloth.extend(placed.map(|placed| placed.at(node, 0)));
            self.shown.insert(place, Shown { node, morphs });
        }
    }

    pub(super) fn expressed_morphs(&self) -> BTreeSet<ElementRef> {
        let home = Scope::Owner(Owner::Body);
        self.document
            .body
            .expressions
            .iter()
            .flat_map(|expression| &expression.morphs)
            .map(|bind| bind.morph.resolved(&home))
            .collect()
    }

    pub(super) fn surface(
        &mut self,
        place: &PartRef,
        part: &Part,
        worn: &Worn,
        expressed: &BTreeSet<ElementRef>,
    ) -> Option<Surface> {
        if part.definition.own_view == OwnView::Only {
            return None;
        }
        let hidden = worn.hidden.faces(&part.mesh);
        let mut mesh = part
            .mesh
            .with_faces(|face| hidden.binary_search(&face).is_err());
        if mesh.face_count() == 0 {
            return None;
        }
        if self.is_puppet {
            let fixed: Vec<Fixed> = mesh
                .morphs
                .iter()
                .filter_map(|morph| {
                    let element = place.element(morph.key.clone());
                    let value = self.resolved.morphs.get(&element).copied()?;
                    (value != 0.0).then(|| Fixed {
                        morph: morph.key.clone(),
                        value,
                        stays: expressed.contains(&element),
                    })
                })
                .collect();
            fix_morphs(&mut mesh, &fixed);
        }
        Some(self.converted(place, part, worn, mesh))
    }

    fn converted(&mut self, place: &PartRef, part: &Part, worn: &Worn, source: Mesh) -> Surface {
        let home = Scope::Part(place.clone());
        let name = &part.definition.name;
        let slots = &part.definition.materials;
        let materials: Vec<Option<MaterialId>> = slots
            .iter()
            .map(|slot| {
                worn.materials
                    .get(&slot.key)
                    .and_then(|material| self.materials.get(material).copied())
            })
            .collect();
        let joints: Vec<Option<u16>> = source
            .weights
            .iter()
            .flat_map(|weights| &weights.joints)
            .map(|joint| {
                let index = self.rig.index(&joint.resolved(&home))?;
                u16::try_from(index).ok()
            })
            .collect();
        let has_own_normals = |morph: &Morph| !morph.shape.normals.corners.is_empty();
        let mut whole = source.clone();
        whole.morphs.retain(|morph| !has_own_normals(morph));
        for morph in &mut whole.morphs {
            morph.between.clear();
        }
        let mut polymesh = whole.to_polymesh();
        let drawn = source.drawn_faces();
        if !drawn.is_sorted() {
            let faces: Vec<(u32, Vec<u32>)> = drawn
                .iter()
                .map(|&face| {
                    let corners = polymesh.face(face as usize);
                    (face, corners.map(|corner| corner as u32).collect())
                })
                .collect();
            polymesh.rebuild_faces(faces.iter().map(|(face, corners)| (*face, &corners[..])));
        }
        let colors = match source.colors.first() {
            Some(layer) => ColorSource::Named(layer.key.to_string()),
            None => ColorSource::None,
        };
        let mut options = ToMesh::new(name.clone())
            .colors(colors)
            .joints(joints)
            .materials(materials);
        if let Some(map) = source.uv_maps.first() {
            options = options.uv_map(map.key.as_str());
        }
        let converted = polymesh.to_mesh(&options);
        let mut mesh = converted.mesh;
        mesh.name = name.clone();

        let vertices = LazyCell::new(|| {
            let corner_vertices = corner_vertices(&mesh.polygons);
            let ids = arranged_corners(&source, &drawn);
            VertexPlaces::new(&source, &converted.vertex_points, &ids, corner_vertices)
        });
        let mut shaded = std::mem::take(&mut mesh.morph_targets).into_iter();
        mesh.morph_targets = source
            .morphs
            .iter()
            .map(|morph| match has_own_normals(morph) {
                true => vertices.target(&morph.name, &morph.shape),
                false => MorphTarget {
                    name: morph.name.clone(),
                    ..shaded.next().unwrap_or_default()
                },
            })
            .collect();
        for (submesh, &slot) in mesh.submeshes.iter_mut().zip(&converted.slots) {
            if let Some(slot) = slots.get(slot as usize) {
                submesh.name = slot.key.to_string();
            }
        }
        Surface {
            slots: converted
                .slots
                .iter()
                .filter_map(|&slot| slots.get(slot as usize))
                .map(|slot| slot.key.clone())
                .collect(),
            vertex_points: converted.vertex_points,
            mesh,
            source,
        }
    }
}

pub(crate) fn corner_vertices(polygons: &Option<Polygons>) -> &[u32] {
    polygons
        .as_ref()
        .map_or(&[], |polygons| polygons.corner_vertices.as_slice())
}

fn vertices_by_point(source: &Mesh, vertex_points: &[u32]) -> FxHashMap<u32, Vec<u32>> {
    let mut points: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for (vertex, &point) in vertex_points.iter().enumerate() {
        points
            .entry(source.points[point as usize])
            .or_default()
            .push(vertex as u32);
    }
    points
}

pub(crate) fn arranged_corners(mesh: &Mesh, drawn: &[u32]) -> Vec<CornerId> {
    let ids = mesh.corner_ids();
    drawn
        .iter()
        .flat_map(|&face| mesh.face_corners(face as usize))
        .map(|corner| ids[corner])
        .collect()
}

pub(crate) struct VertexPlaces {
    points: FxHashMap<u32, Vec<u32>>,
    corners: FxHashMap<CornerId, u32>,
}

impl VertexPlaces {
    fn new(
        source: &Mesh,
        vertex_points: &[u32],
        corner_ids: &[CornerId],
        corner_vertices: &[u32],
    ) -> VertexPlaces {
        VertexPlaces {
            points: vertices_by_point(source, vertex_points),
            corners: corner_ids
                .iter()
                .copied()
                .zip(corner_vertices.iter().copied())
                .collect(),
        }
    }

    fn target(&self, name: &str, shape: &MorphShape) -> MorphTarget {
        let mut normals: FxHashMap<u32, Vec3> = FxHashMap::default();
        let CornerDeltas { corners, values } = &shape.normals;
        for (corner, delta) in corners.iter().zip(values.iter()) {
            if let Some(&vertex) = self.corners.get(corner) {
                normals.insert(vertex, *delta);
            }
        }
        let mut target = MorphTarget::new(name);
        for (id, delta) in shape.points.iter().zip(shape.positions.iter()) {
            for &vertex in self.points.get(id).into_iter().flatten() {
                let normal = normals.remove(&vertex).unwrap_or(Vec3::ZERO);
                target.push(vertex, *delta, Some(normal));
            }
        }
        for (vertex, normal) in normals {
            target.push(vertex, Vec3::ZERO, Some(normal));
        }
        target.merge(Repeats::KeepFirst);
        target
    }
}
