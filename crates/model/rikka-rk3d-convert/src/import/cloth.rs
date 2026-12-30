use std::collections::BTreeMap;
use std::f32::consts::TAU;

use glam::Vec3;
use rikka_humanoid::{Anatomy, folded_name};
use rikka_model_core::{Bounds, Fabric, Holding, HumanBone, MaterialId, Model, NodeId, PartSlot};
use rikka_physics_tailor::{
    AnalyzedPiece, ClothAnalysis, ClothSettings, PieceKind, Preset, Role, VertexKey,
};
use rikka_rk3d::{ElementRef, Garment, Hold, HoldTo, Key, Mesh, Region};
use rustc_hash::{FxHashMap, FxHashSet};

use super::geometry::Whole;
use super::patches::{Fate, Patch, Patches};

const LEAST_CLOTH: f32 = 0.05;
const ELSEWHERE: f32 = 0.05;
const MOSTLY: f32 = 0.6;
const BARE: f32 = 0.5;
const UPPER: f32 = 0.25;
const LAYER: f32 = 0.15;
const SEAM: f32 = 0.01;
const SIDES: usize = 24;
const WAIST: f32 = 0.4;
const CHAIN: u32 = 2;
const TRAILS: f32 = 0.25;
const AROUND: usize = 4;
const COATS: [&str; 7] = [
    "coat",
    "jacket",
    "コート",
    "ジャケット",
    "上着",
    "外套",
    "夹克",
];
const FITTED: &str = "fitted";
const FITTED_NAME: &str = "Fitted";

#[derive(Default)]
pub(super) struct Cloth {
    parts: FxHashMap<(NodeId, PartSlot), Fabric>,
    free: FxHashMap<NodeId, FxHashSet<u32>>,
    pub(super) spared: FxHashSet<NodeId>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Pull {
    hanging: f32,
    trailing: f32,
    elsewhere: f32,
}

impl Pull {
    fn is_worn(self) -> bool {
        let worn = self.hanging + self.trailing;
        worn > 0.0 && self.elsewhere <= ELSEWHERE * worn
    }

    fn is_cloth(self) -> bool {
        self.is_worn() && self.hanging >= self.trailing
    }
}

fn may_hang(slot: PartSlot) -> bool {
    slot.is_garment() && !matches!(slot, PartSlot::Accessories | PartSlot::Shoes)
}

fn is_cloth(preset: Preset) -> bool {
    matches!(preset, Preset::Skirt | Preset::Cape | Preset::Sleeve)
}

struct Dressed {
    node: NodeId,
    slot: PartSlot,
    materials: Vec<MaterialId>,
    members: FxHashSet<u32>,
}

fn dressed(patches: &Patches) -> Vec<Dressed> {
    let mut parts: BTreeMap<(NodeId, PartSlot), Dressed> = BTreeMap::new();
    for (node, patch) in patches.all() {
        let part = parts.entry((node, patch.slot)).or_insert_with(|| Dressed {
            node,
            slot: patch.slot,
            materials: Vec::new(),
            members: FxHashSet::default(),
        });
        part.materials.extend(patch.material);
        part.members.extend(patch.vertices());
    }
    parts.into_values().collect()
}

fn is_upper(bone: HumanBone) -> bool {
    let mut within = std::iter::successors(Some(bone), |bone| bone.parent());
    within.any(|bone| bone == HumanBone::Chest)
}

struct Sheets<'a> {
    model: &'a Model,
    anatomy: &'a Anatomy,
    analysis: &'a ClothAnalysis,
    presets: Vec<Preset>,
    of_vertex: FxHashMap<VertexKey, usize>,
    of_bone: FxHashMap<NodeId, usize>,
    slots: Vec<Option<PartSlot>>,
}

impl<'a> Sheets<'a> {
    fn new(
        model: &'a Model,
        anatomy: &'a Anatomy,
        analysis: &'a ClothAnalysis,
        patches: &Patches,
    ) -> Sheets<'a> {
        let mut presets = Vec::new();
        let mut of_vertex = FxHashMap::default();
        let mut pulls: BTreeMap<(NodeId, usize), f32> = BTreeMap::new();
        for piece in analysis.pieces() {
            if piece.kind != PieceKind::Sheet || !is_cloth(piece.preset) {
                continue;
            }
            let sheet = presets.len();
            presets.push(piece.preset);
            for &key in piece.members() {
                of_vertex.insert(key, sheet);
                for (joint, weight) in held_by(model, key.node, key.vertex) {
                    let swing = anatomy.swing(joint);
                    if swing.is_some_and(|swing| !swing.is_flesh()) {
                        *pulls.entry((joint, sheet)).or_default() += weight;
                    }
                }
            }
        }
        let mut most: FxHashMap<NodeId, (f32, usize)> = FxHashMap::default();
        for ((bone, sheet), pull) in pulls {
            let held = most.entry(bone).or_insert((pull, sheet));
            if pull > held.0 {
                *held = (pull, sheet);
            }
        }
        let mut sheets = Sheets {
            model,
            anatomy,
            analysis,
            slots: vec![None; presets.len()],
            presets,
            of_vertex,
            of_bone: most
                .into_iter()
                .map(|(bone, (_, sheet))| (bone, sheet))
                .collect(),
        };
        let mut counts: BTreeMap<(usize, PartSlot), usize> = BTreeMap::new();
        for (node, patch) in patches.all().filter(|(_, patch)| may_hang(patch.slot)) {
            if let Some((sheet, count)) = sheets.most(node, patch.vertices(), MOSTLY) {
                *counts.entry((sheet, patch.slot)).or_default() += count;
            }
        }
        let mut largest = vec![0; sheets.slots.len()];
        for ((sheet, slot), count) in counts {
            if count > largest[sheet] {
                largest[sheet] = count;
                sheets.slots[sheet] = Some(slot);
            }
        }
        sheets
    }

    fn most(&self, node: NodeId, vertices: &[u32], share: f32) -> Option<(usize, usize)> {
        let mut counts = vec![0usize; self.presets.len()];
        for &vertex in vertices {
            if let Some(&sheet) = self.of_vertex.get(&VertexKey::new(node, vertex)) {
                counts[sheet] += 1;
            }
        }
        let (sheet, count) = counts
            .into_iter()
            .enumerate()
            .max_by_key(|(sheet, count)| (*count, usize::MAX - sheet))?;
        (count > 0 && count as f32 >= share * vertices.len() as f32).then_some((sheet, count))
    }

    fn carried(&self, node: NodeId, vertices: &[u32]) -> Option<usize> {
        let mut pulls = vec![0.0f32; self.presets.len()];
        let mut total = 0.0;
        for &vertex in vertices {
            for (joint, weight) in held_by(self.model, node, vertex) {
                total += weight;
                if let Some(&sheet) = self.of_bone.get(&joint) {
                    pulls[sheet] += weight;
                }
            }
        }
        let pulls = pulls.into_iter().enumerate();
        let (sheet, pull) = pulls.max_by(|(_, one), (_, other)| one.total_cmp(other))?;
        (pull > 0.0 && pull >= MOSTLY * total).then_some(sheet)
    }

    fn bare(&self, node: NodeId, vertices: &[u32]) -> f32 {
        let bare = vertices.iter().filter(|&&vertex| {
            let role = self.analysis.role(VertexKey::new(node, vertex));
            role == Some(Role::Body)
        });
        bare.count() as f32 / vertices.len().max(1) as f32
    }

    fn is_worn_high(&self, node: NodeId, vertices: &[u32]) -> bool {
        let upper = vertices.iter().filter(|&&vertex| {
            let most = held_by(self.model, node, vertex)
                .max_by(|(_, one), (_, other)| one.total_cmp(other));
            let own = most.filter(|(joint, _)| self.anatomy.swing(*joint).is_none());
            own.and_then(|(joint, _)| self.anatomy.region(joint))
                .is_some_and(is_upper)
        });
        upper.count() as f32 >= UPPER * vertices.len() as f32
    }

    fn slots(&self, patches: &Patches) -> Vec<PartSlot> {
        let mut is_high = vec![false; self.presets.len()];
        for (node, patch) in patches.all() {
            if let Some(sheet) = patch.sheet {
                is_high[sheet] |= self.is_worn_high(node, patch.vertices());
            }
        }
        let sheets = self.slots.iter().zip(&self.presets).zip(is_high);
        sheets
            .map(|((slot, preset), is_high)| {
                slot.unwrap_or(match (preset, is_high) {
                    (Preset::Skirt, false) => PartSlot::Bottom,
                    _ => PartSlot::Top,
                })
            })
            .collect()
    }

    fn fate(&self, node: NodeId, patch: &Patch) -> Fate {
        if may_hang(patch.slot) || matches!(patch.slot, PartSlot::Hair | PartSlot::Face) {
            return Fate::Stays;
        }
        match self.most(node, patch.vertices(), MOSTLY) {
            Some((sheet, _)) => Fate::JoinsSheet(sheet),
            None => Fate::FallsApart,
        }
    }

    fn sheet_of(&self, node: NodeId, patch: &Patch, vertices: &[u32]) -> Option<usize> {
        let share = match patch.slot.is_garment() {
            true => MOSTLY,
            false => LEAST_CLOTH,
        };
        let is_clothing = patch.slot != PartSlot::Body || self.bare(node, vertices) < BARE;
        self.most(node, vertices, share)
            .filter(|_| is_clothing)
            .map(|(sheet, _)| sheet)
            .or_else(|| self.carried(node, vertices))
    }
}

fn held_by(model: &Model, node: NodeId, vertex: u32) -> impl Iterator<Item = (NodeId, f32)> + '_ {
    let held = model.node(node);
    let skin = held.skin.map(|skin| model.skin(skin));
    let mesh = held.mesh.map(|mesh| model.mesh(mesh));
    let influences = mesh.and_then(|mesh| mesh.vertices.influences(vertex as usize));
    let influences = influences.into_iter().flatten();
    influences
        .filter_map(move |(joint, weight)| Some((*skin?.joints.get(usize::from(joint))?, weight)))
}

fn held_faces(mesh: &Mesh, fitted: &[bool]) -> Vec<usize> {
    let points = |face: usize| {
        let corners = mesh.corners[mesh.face_corners(face)].iter();
        corners.map(|&point| point as usize)
    };
    let mut held: Vec<bool> = (0..mesh.face_count())
        .map(|face| points(face).all(|point| fitted[point]))
        .collect();
    let layers = mesh.to_polymesh().face_components();
    let mut faces: Vec<Vec<usize>> = vec![Vec::new(); layers.count];
    for (face, layer) in layers.ids.iter().enumerate() {
        faces[*layer as usize].push(face);
    }
    let largest = faces.iter().map(Vec::len).max().unwrap_or(0);
    for layer in faces {
        if (layer.len() as f32) < LAYER * largest as f32 {
            continue;
        }
        let place = |face: usize| points(face).map(|point| mesh.positions[point]);
        let bounds = Bounds::from_points(layer.iter().flat_map(|&face| place(face)));
        let middle = (bounds.min + bounds.max) * 0.5;
        let side = |at: Vec3| {
            let turn = (at.x - middle.x).atan2(at.z - middle.z) / TAU + 0.5;
            ((turn * SIDES as f32) as usize).min(SIDES - 1)
        };
        let mut tops = [f32::MIN; SIDES];
        for at in layer.iter().flat_map(|&face| place(face)) {
            tops[side(at)] = tops[side(at)].max(at.y);
        }
        let lowest = bounds.max.y - WAIST * bounds.size().y;
        let top_of = |face: usize| {
            let is_top = |at: &Vec3| at.y >= lowest && at.y >= tops[side(*at)] - SEAM;
            place(face).find(is_top).map(side)
        };
        let (mut hangs, mut is_sewn) = ([false; SIDES], [false; SIDES]);
        for &face in &layer {
            if let Some(side) = top_of(face) {
                hangs[side] = true;
                is_sewn[side] |= held[face];
            }
        }
        let count = |sides: [bool; SIDES]| sides.into_iter().filter(|side| *side).count();
        if count(is_sewn) * 2 > count(hangs) {
            continue;
        }
        for face in layer {
            held[face] |= top_of(face).is_some() || points(face).any(|point| fitted[point]);
        }
    }
    (0..held.len()).filter(|&face| held[face]).collect()
}

fn fabric<'n>(names: impl Iterator<Item = &'n str>) -> Fabric {
    let is_coat = names.map(folded_name).any(|name| {
        let mut coats = COATS.iter();
        coats.any(|coat| name.contains(coat))
    });
    match is_coat {
        true => Fabric::COATING,
        false => Fabric::COTTON,
    }
}

fn tuned(fabric: Fabric, piece: &AnalyzedPiece) -> Fabric {
    let (set, before) = (&piece.style, piece.suggested_preset.style());
    let share = |set: f32, before: f32| match before > 0.0 && set > 0.0 {
        true => set / before,
        false => 1.0,
    };
    let tuned = Fabric {
        weight: fabric.weight * share(set.gravity, before.gravity),
        thickness: fabric.thickness * share(set.thickness, before.thickness),
        bend: fabric.bend * share(set.bend, before.bend),
        friction: fabric.friction * share(set.friction, before.friction),
        ..fabric
    };
    match tuned.is_valid() {
        true => tuned,
        false => fabric,
    }
}

impl Cloth {
    pub(super) fn find(
        model: &Model,
        anatomy: &Anatomy,
        patches: &mut Patches,
        cloth_settings: &ClothSettings,
    ) -> Cloth {
        let Ok(analysis) = ClothAnalysis::new(model, anatomy, cloth_settings) else {
            return Cloth::default();
        };
        let mut cloth = Cloth::default();
        let mut hanging: FxHashSet<VertexKey> = FxHashSet::default();
        for piece in analysis.pieces().iter().filter(|piece| piece.enabled) {
            if piece.kind == PieceKind::Sheet && is_cloth(piece.preset) {
                hanging.extend(piece.members());
            }
        }
        let sheets = Sheets::new(model, anatomy, &analysis, patches);
        patches.hand_to_sheets(
            model,
            |node, patch| sheets.fate(node, patch),
            |node, patch, island| sheets.sheet_of(node, patch, island),
        );
        let slots = sheets.slots(patches);
        for patch in patches.all_mut() {
            patch.slot = patch.sheet.map_or(patch.slot, |sheet| slots[sheet]);
        }
        let parts = dressed(patches);
        let mut pulls = vec![Pull::default(); model.nodes.len()];
        for part in &parts {
            for &vertex in &part.members {
                let is_hanging = hanging.contains(&VertexKey::new(part.node, vertex));
                for (joint, weight) in held_by(model, part.node, vertex) {
                    let pull = &mut pulls[joint.index()];
                    match (may_hang(part.slot), is_hanging) {
                        (true, true) => pull.hanging += weight,
                        (true, false) => pull.trailing += weight,
                        (false, _) => pull.elsewhere += weight,
                    }
                }
            }
        }
        cloth.spare(model, anatomy, pulls);
        for part in parts.iter().filter(|part| may_hang(part.slot)) {
            let free: Vec<u32> = part
                .members
                .iter()
                .copied()
                .filter(|&vertex| {
                    let pull: f32 = held_by(model, part.node, vertex)
                        .filter(|(joint, _)| cloth.spared.contains(joint))
                        .map(|(_, weight)| weight)
                        .sum();
                    let key = VertexKey::new(part.node, vertex);
                    let is_loose = analysis.role(key) == Some(Role::Free) && hanging.contains(&key);
                    match cloth_settings.paint_at(key).role {
                        Some(Role::Free) => true,
                        Some(_) => false,
                        None => is_loose || pull >= TRAILS,
                    }
                })
                .collect();
            if free.len() as f32 >= LEAST_CLOTH * part.members.len().max(1) as f32 {
                let names = part
                    .materials
                    .iter()
                    .map(|&material| model.material(material).name.as_str())
                    .chain([model.node(part.node).name.as_str()]);
                let share = |piece: &AnalyzedPiece| {
                    let own = free.iter().map(|&vertex| VertexKey::new(part.node, vertex));
                    own.filter(|&key| piece.contains(key)).count()
                };
                let pieces = analysis.pieces().iter().rev();
                let worn = pieces
                    .map(|piece| (share(piece), piece))
                    .max_by_key(|(count, _)| *count)
                    .and_then(|(count, piece)| (count > 0).then_some(piece));
                let fabric = match worn {
                    Some(piece) => tuned(fabric(names), piece),
                    None => fabric(names),
                };
                cloth.parts.insert((part.node, part.slot), fabric);
                cloth.free.entry(part.node).or_default().extend(free);
            }
        }
        cloth
    }

    fn spare(&mut self, model: &Model, anatomy: &Anatomy, mut pulls: Vec<Pull>) {
        let mut depth = vec![1u32; model.nodes.len()];
        let mut moves_body = vec![false; model.nodes.len()];
        for (_, node) in anatomy.humanoid().bones().chain(anatomy.twists()) {
            moves_body[node.index()] = true;
        }
        for swing in anatomy.swings().iter().filter(|swing| swing.is_flesh()) {
            for node in swing.nodes() {
                moves_body[node.index()] = true;
            }
        }
        let order = model.order();
        for &node in order.iter().rev() {
            if let Some(above) = model.node(node).parent {
                let (at, above) = (node.index(), above.index());
                let own = pulls[at];
                pulls[above].hanging += own.hanging;
                pulls[above].trailing += own.trailing;
                pulls[above].elsewhere += own.elsewhere;
                depth[above] = depth[above].max(depth[at] + 1);
                moves_body[above] |= moves_body[at];
            }
        }
        let is_chain = |node: NodeId| {
            let at = node.index();
            depth[at] >= CHAIN && !moves_body[at] && pulls[at].is_worn()
        };
        for node in order {
            let above = model.node(node).parent;
            let hangs = above.is_some_and(|above| self.spared.contains(&above));
            let is_one_of_many = || {
                let children = above.map(|above| model.node(above).children.iter());
                let chains = children.into_iter().flatten();
                chains
                    .filter(|&&child| is_chain(child))
                    .nth(AROUND - 1)
                    .is_some()
            };
            if hangs || (is_chain(node) && (pulls[node.index()].is_cloth() || is_one_of_many())) {
                self.spared.insert(node);
            }
        }
    }

    fn is_free(&self, node: NodeId, vertex: u32) -> bool {
        let free = self.free.get(&node);
        free.is_some_and(|free| free.contains(&vertex))
    }

    pub(super) fn garment(
        &self,
        node: NodeId,
        slot: PartSlot,
        whole: &Whole,
        mesh: &mut Mesh,
    ) -> Option<Garment> {
        let fabric = self.parts.get(&(node, slot))?;
        let is_fitted = |&point: &u32| {
            let id = mesh.points[point as usize];
            let place = whole.mesh.point_index(id);
            place.is_some_and(|place| !self.is_free(node, whole.point_vertices[place]))
        };
        let fitted: Vec<bool> = (0..mesh.point_count() as u32)
            .map(|point| is_fitted(&point))
            .collect();
        let fitted: Vec<u32> = held_faces(mesh, &fitted)
            .into_iter()
            .map(|face| mesh.faces[face])
            .collect();
        let mut garment = Garment::new(*fabric);
        if !fitted.is_empty() {
            let key = Key::new(FITTED).expect("the name is a key");
            garment.holds.push(Hold {
                key: key.clone(),
                region: ElementRef::local(key.clone()),
                to: HoldTo::Body,
                how: Holding::Fixed,
            });
            let region = Region {
                name: FITTED_NAME.to_owned(),
                faces: fitted.into(),
            };
            mesh.regions.insert(key, region);
        }
        Some(garment)
    }
}
