use glam::Vec3;
use rikka_model_core::{Garment, Garments, HeldTo, Hold, Holding, Model};
use rikka_spatial::Polyline;
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use crate::cloth_settings::{ClothSettings, Role};
use crate::key::VertexKey;

/// The hold that the vertices of a garment go into that a person painted as fixed.
pub const FIXED_BY_HAND: &str = "fixed-by-hand";

/// The hold that the vertices of a garment go into that a person painted as lying close.
pub const CLOSE_BY_HAND: &str = "close-by-hand";

/// How much a fastener bears.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strength {
    /// It never gives way.
    Endless,
    /// It tears open under this pull, in newtons.
    Newtons(f32),
}

impl Strength {
    #[must_use]
    pub fn of(newtons: Option<f32>) -> Strength {
        newtons.map_or(Strength::Endless, Strength::Newtons)
    }

    #[must_use]
    pub fn newtons(self) -> Option<f32> {
        match self {
            Strength::Endless => None,
            Strength::Newtons(newtons) => Some(newtons),
        }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.newtons()
            .is_none_or(|newtons| newtons.is_finite() && newtons > 0.0)
    }
}

/// What a person changed about one fastener.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FastenerSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strength: Option<Strength>,
    /// Where it sits along its opening, as a share of the length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<f32>,
}

impl FastenerSettings {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.strength.is_none() && self.place.is_none()
    }

    pub(crate) fn sanitized(self) -> FastenerSettings {
        FastenerSettings {
            strength: self.strength.filter(|strength| strength.is_valid()),
            place: self
                .place
                .filter(|place| place.is_finite())
                .map(|place| place.clamp(0.0, 1.0)),
        }
    }
}

fn seam(model: &Model, garment: &Garment, edge: &[u32]) -> Option<Polyline> {
    let node = model.nodes.get(garment.node.index())?;
    let mesh = model.meshes.get(node.mesh?.index())?;
    let positions = edge
        .iter()
        .map(|&vertex| {
            let at = (garment.first + vertex) as usize;
            mesh.vertices.positions.get(at).copied()
        })
        .collect::<Option<Vec<Vec3>>>()?;
    (positions.len() > 1).then(|| Polyline::new(positions))
}

/// Where the fastener at `fastener` of a garment sits along its opening, as a share of the length,
/// unless it runs along all of it or lies on none.
#[must_use]
pub fn fastener_place(model: &Model, garment: &Garment, fastener: usize) -> Option<f32> {
    let (edges, [one, _]) = seated(garment, fastener)?;
    let at = edges[0].iter().position(|&vertex| vertex == one)?;
    seam(model, garment, &edges[0])?.share(at)
}

fn seated(garment: &Garment, fastener: usize) -> Option<(&[Vec<u32>; 2], [u32; 2])> {
    let [link] = garment.fasteners.get(fastener)?.links.as_slice() else {
        return None;
    };
    let ends = [link.from, link.to.vertex];
    let edges = garment
        .openings
        .iter()
        .map(|opening| &opening.edges)
        .find(|edges| edges[0].contains(&ends[0]) && edges[1].contains(&ends[1]))?;
    Some((edges, ends))
}

fn repaint(garment: &mut Garment, cloth_settings: &ClothSettings) {
    let mut painted = FxHashSet::default();
    let mut fixed = Vec::new();
    let mut close = Vec::new();
    for vertex in 0..garment.count {
        let key = VertexKey::new(garment.node, garment.first + vertex);
        match cloth_settings.paint_at(key).role {
            Some(Role::Free) => {}
            Some(Role::Pinned | Role::Skinned | Role::Body) => fixed.push(vertex),
            Some(Role::Clinging) => close.push(vertex),
            None => continue,
        }
        painted.insert(vertex);
    }
    if painted.is_empty() {
        return;
    }
    for hold in &mut garment.holds {
        hold.vertices.retain(|vertex| !painted.contains(vertex));
    }
    for (name, how, vertices) in [
        (FIXED_BY_HAND, Holding::Fixed, fixed),
        (CLOSE_BY_HAND, Holding::CLOSE, close),
    ] {
        let known = garment.holds.iter_mut().find(|hold| hold.name == name);
        match known {
            Some(hold) => hold.vertices.extend(vertices),
            None => garment.holds.push(Hold {
                name: name.to_owned(),
                to: HeldTo::Body,
                how,
                vertices,
            }),
        }
    }
    for hold in &mut garment.holds {
        hold.vertices.sort_unstable();
    }
    garment.holds.retain(|hold| !hold.vertices.is_empty());
}

fn move_fastener(model: &Model, garment: &mut Garment, fastener: usize, place: f32) {
    let moved = seated(garment, fastener).and_then(|(edges, _)| {
        let one = seam(model, garment, &edges[0])?.nearest_to_share(place)?;
        let other = seam(model, garment, &edges[1])?.nearest_to_share(place)?;
        Some([edges[0][one], edges[1][other]])
    });
    if let Some([from, to]) = moved {
        let link = &mut garment.fasteners[fastener].links[0];
        link.from = from;
        link.to.vertex = to;
    }
}

/// The garments of a model as a person's settings change them, unless the model leaves it open
/// what of it is cloth.
#[must_use]
pub fn altered(model: &Model, cloth_settings: &ClothSettings) -> Option<Garments> {
    let mut garments = model.extensions.get::<Garments>()?.clone();
    for garment in &mut garments.garments {
        repaint(garment, cloth_settings);
        if let (Some(fabric), Some(main)) = (
            cloth_settings.fabric(&garment.name),
            garment.fabrics.first_mut(),
        ) {
            *main = fabric;
        }
        for at in 0..garment.fasteners.len() {
            let settings = cloth_settings.fastener(&garment.fasteners[at].name);
            if let Some(strength) = settings.strength {
                garment.fasteners[at].strength = strength.newtons();
            }
            if let Some(place) = settings.place {
                move_fastener(model, garment, at, place);
            }
        }
    }
    Some(garments)
}
