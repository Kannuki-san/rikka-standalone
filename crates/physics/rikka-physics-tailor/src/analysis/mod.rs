mod attach;
mod class;
mod decide;
mod features;
mod group;
mod hard;
mod hints;
mod inner;
mod parts;
mod suggest;

use std::sync::{Arc, OnceLock};

use rikka_humanoid::Anatomy;
use rikka_model_core::{Fabric, Garments, Model, NodeId};

pub(crate) use features::{Head, MeshFeatures};

use crate::altering::altered;
use crate::asset::{Body, PieceKey, PieceKind};
use crate::body;
use crate::cloth_settings::{ClothSettings, Role};
use crate::error::Result;
use crate::figure::Figure;
use crate::key::VertexKey;
use crate::preset::Preset;
use crate::style::Style;
use crate::tailoring::Tailoring;
use class::Class;
use decide::{decide, decide_told};
use group::{Candidate, group};

#[derive(Clone, Debug, PartialEq)]
pub struct AnalyzedPiece {
    pub key: PieceKey,
    pub name: String,
    pub kind: PieceKind,
    pub preset: Preset,
    pub suggested_kind: PieceKind,
    pub suggested_preset: Preset,
    pub enabled: bool,
    pub layer: Option<u8>,
    pub style: Style,
    /// What the garments of the model say it is made of.
    pub fabric: Option<Fabric>,
    members: Vec<VertexKey>,
    pub(crate) vertices: Vec<u32>,
    pub(crate) outfit: Vec<usize>,
}

impl AnalyzedPiece {
    pub(crate) fn base_style(&self) -> Style {
        match &self.fabric {
            Some(fabric) => Style::of(fabric),
            None => self.preset.style(),
        }
    }

    #[must_use]
    pub fn members(&self) -> &[VertexKey] {
        &self.members
    }

    #[must_use]
    pub fn contains(&self, vertex: VertexKey) -> bool {
        self.members.binary_search(&vertex).is_ok()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClothAnalysis {
    parts: Vec<(NodeId, u32, u32)>,
    roles: Vec<Role>,
    clinging: Vec<u32>,
    details: Vec<bool>,
    spreads: Vec<f32>,
    pieces: Vec<AnalyzedPiece>,
    tailoring: Option<Arc<Tailoring>>,
    head: Option<Head>,
    skin: SkinCache,
}

#[derive(Clone, Default)]
struct SkinCache(Arc<OnceLock<Body>>);

impl PartialEq for SkinCache {
    fn eq(&self, _: &SkinCache) -> bool {
        true
    }
}

impl std::fmt::Debug for SkinCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SkinCache")
    }
}

impl ClothAnalysis {
    pub fn new(
        model: &Model,
        anatomy: &Anatomy,
        cloth_settings: &ClothSettings,
    ) -> Result<ClothAnalysis> {
        let figure = Figure::new(model, anatomy)?;
        Ok(ClothAnalysis::of(&figure, cloth_settings))
    }

    pub(crate) fn of(figure: &Figure<'_>, cloth_settings: &ClothSettings) -> ClothAnalysis {
        let told = altered(figure.model, cloth_settings);
        let told = told.map(|garments| Arc::new(Tailoring::new(figure, garments)));
        let tailoring = told.as_deref();
        let features = &mut MeshFeatures::new(figure, tailoring);
        let auto = match tailoring {
            Some(tailoring) => decide_told(features, tailoring),
            None => decide(features),
        };
        let mut roles = auto.roles;
        let mut strands = auto.strands;
        for (key, paint) in cloth_settings.paint_entries() {
            let (None, Some(role), Some(vertex)) = (tailoring, paint.role, figure.index(key))
            else {
                continue;
            };
            let role = match role {
                Role::Clinging => Role::Free,
                role => role,
            };
            roles[vertex as usize] = role;
            if matches!(role, Role::Free | Role::Pinned) && !strands[vertex as usize] {
                strands[vertex as usize] = features.class[vertex as usize].is_hair();
            }
        }
        for (role, drawn) in roles.iter_mut().zip(figure.drawn()) {
            if !drawn && matches!(role, Role::Free | Role::Pinned) {
                *role = Role::Skinned;
            }
        }
        let mut candidates = group(features, &mut roles, &strands);
        if let Some(tailoring) = tailoring {
            candidates.extend(tailored(figure, tailoring, &mut roles));
        }
        let mut pieces: Vec<AnalyzedPiece> = candidates
            .into_iter()
            .map(|candidate| {
                let members: Vec<VertexKey> = candidate
                    .vertices
                    .iter()
                    .map(|vertex| figure.key(*vertex))
                    .collect();
                let mut sorted = members.clone();
                sorted.sort_unstable();
                AnalyzedPiece {
                    key: PieceKey::from(sorted[0]),
                    name: candidate.title.clone(),
                    kind: candidate.kind,
                    preset: candidate.preset,
                    suggested_kind: candidate.kind,
                    suggested_preset: candidate.preset,
                    enabled: true,
                    layer: None,
                    style: match &candidate.fabric {
                        Some(fabric) => Style::of(fabric),
                        None => candidate.preset.style(),
                    },
                    fabric: candidate.fabric,
                    members: sorted,
                    vertices: candidate.vertices,
                    outfit: candidate.outfit,
                }
            })
            .collect();
        pieces.sort_by_key(|piece| piece.key);
        name_pieces(&mut pieces);
        let matched = cloth_settings.matched(&pieces);
        for (piece, index) in pieces.iter_mut().zip(matched) {
            let Some(settings) = index.map(|index| &cloth_settings.pieces()[index]) else {
                piece.style = cloth_settings.tuning().apply(&piece.style);
                continue;
            };
            piece.enabled = settings.enabled;
            piece.preset = settings.preset.unwrap_or(piece.preset);
            piece.kind = settings.kind.unwrap_or(match settings.preset {
                Some(preset) if piece.suggested_kind == PieceKind::Sheet => preset.kind(),
                _ => piece.kind,
            });
            piece.layer = settings.layer;
            piece.style = cloth_settings
                .tuning()
                .apply(&settings.resolved_style(&piece.base_style()));
        }
        ClothAnalysis {
            parts: figure
                .parts
                .iter()
                .map(|part| (part.node, part.first, part.len))
                .collect(),
            roles,
            clinging: tailoring.map_or_else(Vec::new, Tailoring::clinging),
            details: features
                .class
                .iter()
                .map(|class| *class == Class::Detail)
                .collect(),
            spreads: spreads(figure, cloth_settings),
            pieces,
            tailoring: told,
            head: features.head,
            skin: SkinCache::default(),
        }
    }

    #[must_use]
    pub fn pieces(&self) -> &[AnalyzedPiece] {
        &self.pieces
    }

    /// What the model says is cloth, with the settings worked in, unless it leaves that open.
    #[must_use]
    pub fn garments(&self) -> Option<&Garments> {
        self.tailoring().map(Tailoring::told)
    }

    pub(crate) fn tailoring(&self) -> Option<&Tailoring> {
        self.tailoring.as_deref()
    }

    #[must_use]
    pub fn role(&self, vertex: VertexKey) -> Option<Role> {
        self.index(vertex).map(|index| self.role_at(index))
    }

    pub fn vertices(&self) -> impl Iterator<Item = (VertexKey, Role)> + '_ {
        self.parts.iter().flat_map(move |(node, first, len)| {
            (0..*len)
                .map(move |vertex| (VertexKey::new(*node, vertex), self.role_at(first + vertex)))
        })
    }

    fn role_at(&self, index: u32) -> Role {
        match self.clinging.binary_search(&index) {
            Ok(_) => Role::Clinging,
            Err(_) => self.roles[index as usize],
        }
    }

    pub(crate) fn roles(&self) -> &[Role] {
        &self.roles
    }

    pub(crate) fn details(&self) -> &[bool] {
        &self.details
    }

    pub(crate) fn spreads(&self) -> &[f32] {
        &self.spreads
    }

    pub(crate) fn head(&self) -> Option<Head> {
        self.head
    }

    pub(crate) fn skin_body(&self, figure: &Figure<'_>) -> &Body {
        self.skin
            .0
            .get_or_init(|| body::skin_body(figure, &self.roles))
    }

    fn index(&self, vertex: VertexKey) -> Option<u32> {
        let at = self
            .parts
            .binary_search_by_key(&vertex.node.index(), |(node, _, _)| node.index())
            .ok()?;
        let (_, first, len) = self.parts[at];
        (vertex.vertex < len).then(|| first + vertex.vertex)
    }
}

fn tailored(figure: &Figure<'_>, tailoring: &Tailoring, roles: &mut [Role]) -> Vec<Candidate> {
    let drawn = figure.drawn();
    let mut candidates = Vec::new();
    for outfit in tailoring.outfits() {
        let mut vertices = Vec::new();
        for (vertex, role) in tailoring.members(figure, &outfit) {
            if drawn[vertex as usize] {
                roles[vertex as usize] = role;
                if role != Role::Skinned {
                    vertices.push(vertex);
                }
            }
        }
        let largest = tailoring.largest(&outfit);
        if let Some(largest) = largest.filter(|_| !vertices.is_empty()) {
            candidates.push(Candidate {
                vertices,
                kind: PieceKind::Sheet,
                preset: Preset::Cape,
                title: largest.title.clone(),
                fabric: largest.fabrics.first().copied(),
                outfit,
            });
        }
    }
    candidates
}

fn name_pieces(pieces: &mut [AnalyzedPiece]) {
    let titles: Vec<String> = pieces.iter().map(|piece| piece.name.clone()).collect();
    for (index, piece) in pieces.iter_mut().enumerate() {
        let shared = titles
            .iter()
            .enumerate()
            .any(|(other, title)| other != index && *title == piece.name);
        piece.name = match (piece.name.is_empty(), shared) {
            (true, _) => piece.preset.name().to_string(),
            (false, true) => format!("{} ({})", piece.name, piece.preset.name()),
            (false, false) => piece.name.clone(),
        };
    }
    let names: Vec<String> = pieces.iter().map(|piece| piece.name.clone()).collect();
    for (index, piece) in pieces.iter_mut().enumerate() {
        let before = names[..index]
            .iter()
            .filter(|name| **name == names[index])
            .count();
        let after = names[index + 1..].iter().any(|name| *name == names[index]);
        if before > 0 || after {
            piece.name = format!("{} {}", names[index], before + 1);
        }
    }
}

fn spreads(figure: &Figure<'_>, cloth_settings: &ClothSettings) -> Vec<f32> {
    let mut spreads = vec![1.0; figure.vertices.len()];
    for (key, paint) in cloth_settings.paint_entries() {
        if let (Some(spread), Some(vertex)) = (paint.spread, figure.index(key)) {
            spreads[vertex as usize] = spread;
        }
    }
    spreads
}
