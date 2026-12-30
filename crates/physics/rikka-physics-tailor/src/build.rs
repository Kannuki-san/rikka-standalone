use glam::Vec3;
use rikka_humanoid::Anatomy;
use rikka_model_core::{Model, NodeId};

use crate::PARALLEL;
use crate::analysis::{AnalyzedPiece, ClothAnalysis};
use crate::asset::{Body, ClothAsset, Piece, PieceKind};
use crate::body::{colliders, skin_of, worn_body};
use crate::budget::Budget;
use crate::cloth_settings::{ClothSettings, Role};
use crate::constraints::{ConstraintContext, Seams, build_constraints};
use crate::error::Result;
use crate::figure::Figure;
use crate::geometry::{Feature, TriangleTree, doubled_area_normal};
use crate::layers::layer;
use crate::outside::{limbs, outside};
use crate::proxy::Proxy;
use crate::separate::separate;
use crate::sheet::Sheet;
use crate::strands::{BandWidths, strands};
use crate::support::supports;
use crate::tailoring::Tailoring;

const GROWTH: f32 = 1.2;
const ROUNDS: usize = 16;
const SHRINKING: f32 = 0.97;
const PATIENCE: usize = 4;
const SETTLED_REACH: f32 = 0.02;
const FAR: f32 = 1.0;

struct Draft<'a> {
    piece: &'a AnalyzedPiece,
    sheet: Option<Sheet>,
    ribbon: Option<Proxy>,
    spacing: f32,
    is_stale: bool,
    fewest: usize,
    stuck: usize,
}

impl Draft<'_> {
    fn count(&self) -> usize {
        self.sheet.as_ref().map_or(0, Sheet::count) + self.ribbon.as_ref().map_or(0, Proxy::len)
    }

    fn settle(&mut self) {
        let count = self.count();
        let shrinks = (count as f32) < SHRINKING * self.fewest as f32;
        self.stuck = if shrinks { 0 } else { self.stuck + 1 };
        self.fewest = self.fewest.min(count);
        self.is_stale = false;
    }
}

pub(crate) fn clear(pieces: &mut [Piece], body: &Body) {
    let tree = TriangleTree::new(
        body.surfaces()
            .map(|corners| corners.map(|corner| body.vertices[corner as usize].rest))
            .collect(),
    );
    for particle in pieces.iter_mut().flat_map(|piece| &mut piece.particles) {
        particle.clearance = match tree.nearest(particle.rest, FAR) {
            Some(hit) => {
                let away = particle.rest - hit.closest.point;
                let behind = matches!(hit.closest.feature, Feature::Face)
                    && away.dot(doubled_area_normal(tree.corners(hit.triangle))) < 0.0;
                if behind { -hit.distance } else { hit.distance }
            }
            None => FAR,
        };
    }
}

impl ClothAsset {
    pub fn build(
        model: &Model,
        anatomy: &Anatomy,
        cloth_settings: &ClothSettings,
        budget: Budget,
    ) -> Result<ClothAsset> {
        let figure = Figure::new(model, anatomy)?;
        let analysis = ClothAnalysis::of(&figure, cloth_settings);
        Ok(ClothAsset::assemble(&figure, &analysis, budget))
    }

    pub fn from_analysis(
        model: &Model,
        anatomy: &Anatomy,
        analysis: &ClothAnalysis,
        budget: Budget,
    ) -> Result<ClothAsset> {
        let figure = Figure::new(model, anatomy)?;
        Ok(ClothAsset::assemble(&figure, analysis, budget))
    }

    fn assemble(figure: &Figure<'_>, analysis: &ClothAnalysis, budget: Budget) -> ClothAsset {
        let budget = budget.sanitized();
        let tailoring = analysis.tailoring();
        let cuts = tailoring.map_or(&[][..], Tailoring::cuts);
        let head = analysis.head();
        let mut roles = analysis.roles().to_vec();
        for piece in analysis.pieces().iter().filter(|piece| !piece.enabled) {
            for vertex in &piece.vertices {
                roles[*vertex as usize] = Role::Skinned;
            }
        }
        let skin = skin_of(analysis.skin_body(figure).clone());
        let spreads = analysis.spreads();
        let sheet_of = |piece: &AnalyzedPiece| Sheet::new(figure, &piece.vertices, &roles, cuts);
        let mut drafts: Vec<Draft<'_>> = analysis
            .pieces()
            .iter()
            .filter(|piece| piece.enabled)
            .map(|piece| Draft {
                piece,
                sheet: match piece.kind {
                    PieceKind::Sheet => sheet_of(piece),
                    PieceKind::Strands => None,
                },
                ribbon: None,
                spacing: budget.spacing,
                is_stale: true,
                fewest: usize::MAX,
                stuck: 0,
            })
            .collect();
        for _ in 0..ROUNDS {
            for draft in drafts.iter_mut().filter(|draft| draft.is_stale) {
                match draft.piece.kind {
                    PieceKind::Sheet => {
                        if let Some(sheet) = &mut draft.sheet {
                            sheet.reduce(draft.spacing, &skin.shell);
                        }
                    }
                    PieceKind::Strands => {
                        draft.ribbon = strands(
                            figure,
                            head,
                            &draft.piece.vertices,
                            &roles,
                            spreads,
                            BandWidths::from_band(draft.spacing),
                        );
                    }
                }
                draft.settle();
            }
            let counts: Vec<usize> = drafts.iter().map(Draft::count).collect();
            let limit = budget.piece_limit(&counts);
            for draft in &mut drafts {
                if draft.count() > limit && draft.stuck < PATIENCE {
                    draft.spacing *= GROWTH;
                    draft.is_stale = true;
                }
            }
            if !drafts.iter().any(|draft| draft.is_stale) {
                break;
            }
        }
        for draft in &mut drafts {
            if draft.piece.kind == PieceKind::Strands && draft.ribbon.is_none() {
                draft.sheet = sheet_of(draft.piece);
                if let Some(sheet) = &mut draft.sheet {
                    sheet.reduce(draft.spacing, &skin.shell);
                }
            }
        }
        let context = ConstraintContext {
            figure,
            body: &skin.shell,
            body_normals: &skin.normals,
            body_triangles: &skin.body.triangles,
            root: figure.model.roots.first().copied().unwrap_or(NodeId(0)),
            seams: Seams::Pinned,
        };
        let mut pieces = Vec::new();
        let mut overrides = Vec::new();
        for draft in drafts {
            let piece = draft.piece;
            let proxy = match draft.ribbon {
                Some(ribbon) => Some(ribbon),
                None => draft
                    .sheet
                    .and_then(|sheet| sheet.proxy(figure, spreads, cuts)),
            };
            let Some(proxy) = proxy else {
                continue;
            };
            let blank = Piece {
                key: piece.key,
                name: piece.name.clone(),
                kind: piece.kind,
                preset: piece.preset,
                style: piece.style.clone(),
                layer: 0,
                outside: Vec::new(),
                particles: Vec::new(),
                edges: Vec::new(),
                bends: Vec::new(),
                tethers: Vec::new(),
                ties: Vec::new(),
                triangles: Vec::new(),
                strand_nodes: Vec::new(),
                bindings: Vec::new(),
            };
            let context = ConstraintContext {
                seams: match tailoring {
                    Some(tailoring) if !piece.outfit.is_empty() => Seams::Tailored {
                        tailoring,
                        outfit: &piece.outfit,
                    },
                    _ => Seams::Pinned,
                },
                ..context
            };
            if let Some(constrained) = build_constraints(&context, proxy, &piece.style, blank) {
                pieces.push(constrained);
                overrides.push(piece.layer);
            }
        }
        layer(&mut pieces, &overrides);
        let held = PARALLEL.map(&pieces, supports);
        for (piece, held) in pieces.iter_mut().zip(held) {
            for (particle, support) in piece.particles.iter_mut().zip(held) {
                particle.support = support;
            }
        }
        let samples: Vec<(Vec3, f32)> = pieces
            .iter()
            .flat_map(|piece| piece.particles.iter())
            .filter(|particle| !particle.pinned && particle.reach >= SETTLED_REACH)
            .map(|particle| (particle.rest, particle.radius))
            .collect();
        let solid: Vec<bool> = roles
            .iter()
            .zip(analysis.details())
            .zip(figure.drawn())
            .map(|((role, detail), drawn)| {
                drawn
                    && match role {
                        Role::Body => true,
                        Role::Skinned => !detail,
                        Role::Free | Role::Pinned | Role::Clinging => false,
                    }
            })
            .collect();
        let mut body = skin.body;
        let worn = worn_body(figure, &solid, &roles);
        let base = body.vertices.len() as u32;
        body.vertices.extend(worn.vertices);
        body.worn = worn
            .triangles
            .into_iter()
            .map(|corners| corners.map(|corner| corner + base))
            .collect();
        separate(&mut body, &pieces);
        body.colliders = colliders(figure, &solid, &samples);
        clear(&mut pieces, &body);
        let limbs = limbs(figure.anatomy, figure.rest_worlds.len());
        outside(&mut pieces, &body, &limbs, &figure.rest_worlds);
        ClothAsset {
            rest_worlds: figure.rest_worlds.clone(),
            limbs,
            pieces,
            garments: tailoring.map(Tailoring::names).unwrap_or_default(),
            fasteners: tailoring.map(Tailoring::fasteners).unwrap_or_default(),
            body,
        }
    }

    #[must_use]
    pub fn particle_count(&self) -> usize {
        self.pieces.iter().map(|piece| piece.particles.len()).sum()
    }
}
