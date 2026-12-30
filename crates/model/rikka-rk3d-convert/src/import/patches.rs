use std::collections::BTreeMap;

use rikka_model_core::{MaterialAlias, MaterialId, Mesh as ModelMesh, Model, NodeId, PartSlot};
use rikka_polymesh::Unions;
use rustc_hash::FxHashMap;

pub(super) struct Patch {
    pub(super) submesh: usize,
    pub(super) material: Option<MaterialId>,
    pub(super) slot: PartSlot,
    pub(super) sheet: Option<usize>,
    vertices: Vec<u32>,
}

pub(super) enum Fate {
    Stays,
    JoinsSheet(usize),
    FallsApart,
}

impl Patch {
    pub(super) fn vertices(&self) -> &[u32] {
        &self.vertices
    }

    pub(super) fn has(&self, submesh: usize, vertex: u32) -> bool {
        self.submesh == submesh && self.vertices.binary_search(&vertex).is_ok()
    }
}

#[derive(Default)]
pub(super) struct Patches {
    of_node: BTreeMap<NodeId, Vec<Patch>>,
}

fn guessed(
    model: &Model,
    aliases: &[MaterialAlias],
    node: NodeId,
    material: Option<MaterialId>,
) -> PartSlot {
    let of_node = PartSlot::guess([model.node(node).name.as_str()]);
    let Some(material) = material else {
        return of_node;
    };
    let aliases = aliases
        .iter()
        .filter(|alias| alias.material == material)
        .map(|alias| alias.name.as_str());
    let own = model.material(material).name.as_str();
    match PartSlot::guess(std::iter::once(own).chain(aliases)) {
        PartSlot::Other => of_node,
        slot => slot,
    }
}

fn corners(mesh: &ModelMesh, submesh: usize) -> &[u32] {
    match mesh.submeshes.get(submesh) {
        Some(part) => {
            let first = part.first_index as usize;
            &mesh.indices[first..first + part.index_count as usize]
        }
        None => &mesh.indices,
    }
}

fn drawn(mesh: &ModelMesh, submesh: usize) -> Vec<u32> {
    let mut drawn = corners(mesh, submesh).to_vec();
    drawn.sort_unstable();
    drawn.dedup();
    drawn
}

fn islands(mesh: &ModelMesh, patch: &Patch) -> Vec<Vec<u32>> {
    let vertices = &patch.vertices;
    let mut unions = Unions::new(vertices.len());
    let mut places: FxHashMap<[u32; 3], u32> = FxHashMap::default();
    for (at, &vertex) in (0..).zip(vertices) {
        let place = mesh.vertices.positions[vertex as usize] + 0.0;
        let place = place.to_array().map(f32::to_bits);
        unions.join(*places.entry(place).or_insert(at), at);
    }
    for triangle in corners(mesh, patch.submesh).as_chunks::<3>().0 {
        let held = triangle.map(|corner| vertices.binary_search(&corner).map(|at| at as u32));
        if let [Ok(a), Ok(b), Ok(c)] = held {
            unions.join(a, b);
            unions.join(a, c);
        }
    }
    let islands = unions.components();
    let members = islands.members();
    (0..islands.count)
        .map(|island| {
            let own = members.get(island).iter();
            own.map(|&at| vertices[at as usize]).collect()
        })
        .collect()
}

impl Patches {
    pub(super) fn of_prop(model: &Model) -> Patches {
        Patches::new(model, |_, _| PartSlot::Other)
    }

    pub(super) fn guess(model: &Model) -> Patches {
        let aliases = model.material_aliases();
        Patches::new(model, |node, material| {
            guessed(model, &aliases, node, material)
        })
    }

    fn new(model: &Model, slot: impl Fn(NodeId, Option<MaterialId>) -> PartSlot) -> Patches {
        let meshes = model.nodes.iter().enumerate();
        let meshes =
            meshes.filter_map(|(index, held)| Some((NodeId(index as u32), model.mesh(held.mesh?))));
        let of_node = meshes
            .map(|(node, mesh)| {
                let patches = (0..mesh.submeshes.len().max(1))
                    .map(|submesh| {
                        let material = mesh.submeshes.get(submesh).and_then(|part| part.material);
                        Patch {
                            submesh,
                            material,
                            slot: slot(node, material),
                            sheet: None,
                            vertices: drawn(mesh, submesh),
                        }
                    })
                    .collect();
                (node, patches)
            })
            .collect();
        Patches { of_node }
    }

    pub(super) fn of(&self, node: NodeId) -> &[Patch] {
        self.of_node.get(&node).map_or(&[], Vec::as_slice)
    }

    pub(super) fn groups(&self, node: NodeId) -> BTreeMap<PartSlot, Vec<&Patch>> {
        let mut groups: BTreeMap<PartSlot, Vec<&Patch>> = BTreeMap::new();
        for patch in self.of(node) {
            groups.entry(patch.slot).or_default().push(patch);
        }
        groups
    }

    pub(super) fn all(&self) -> impl Iterator<Item = (NodeId, &Patch)> {
        let nodes = self.of_node.iter();
        nodes.flat_map(|(node, patches)| patches.iter().map(|patch| (*node, patch)))
    }

    pub(super) fn all_mut(&mut self) -> impl Iterator<Item = &mut Patch> {
        self.of_node.values_mut().flatten()
    }

    pub(super) fn hand_to_sheets(
        &mut self,
        model: &Model,
        fate: impl Fn(NodeId, &Patch) -> Fate,
        sheet_of: impl Fn(NodeId, &Patch, &[u32]) -> Option<usize>,
    ) {
        for (&node, patches) in &mut self.of_node {
            let Some(mesh) = model.node(node).mesh.map(|mesh| model.mesh(mesh)) else {
                continue;
            };
            let mut parted = Vec::with_capacity(patches.len());
            for mut patch in std::mem::take(patches) {
                match fate(node, &patch) {
                    Fate::Stays => {
                        parted.push(patch);
                        continue;
                    }
                    Fate::JoinsSheet(sheet) => {
                        patch.sheet = Some(sheet);
                        parted.push(patch);
                        continue;
                    }
                    Fate::FallsApart => {}
                }
                let mut moved: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
                let mut stays = Vec::new();
                for vertices in islands(mesh, &patch) {
                    match sheet_of(node, &patch, &vertices) {
                        Some(sheet) => moved.entry(sheet).or_default().extend(vertices),
                        None => stays.extend(vertices),
                    }
                }
                for (sheet, mut vertices) in moved {
                    vertices.sort_unstable();
                    parted.push(Patch {
                        sheet: Some(sheet),
                        vertices,
                        ..patch
                    });
                }
                stays.sort_unstable();
                patch.vertices = stays;
                if !patch.vertices.is_empty() {
                    parted.push(patch);
                }
            }
            *patches = parted;
        }
    }
}
