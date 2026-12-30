mod fitting;
mod trims;

use std::ops::Range;
use std::sync::Arc;

use glam::Vec3;
use rikka_model_core::{Fabric, Fastener, Garment, Garments, HeldTo, Holding};
use rustc_hash::FxHashMap;

pub(crate) use fitting::Fitting;

use crate::asset::Fastener as AssetFastener;
use crate::cloth_settings::Role;
use crate::figure::{Figure, RestTriangle, SAME};
use crate::geometry::{Graph, PointGrid, Union};
use crate::key::VertexKey;

const BESIDE_SLIT: f32 = 0.07;
const MEETS: f32 = 0.03;
const LONE: u32 = u32::MAX;
const WHOLLY: f32 = 0.9;
const EACH_FIRST: u64 = 0x5555_5555_5555_5555;
const OPENINGS: usize = 32;
const BORDER: f32 = 0.06;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cut {
    cloth: u32,
    sides: u64,
    rides: bool,
    width: f32,
}

impl Default for Cut {
    fn default() -> Cut {
        Cut {
            cloth: LONE,
            sides: 0,
            rides: false,
            width: f32::INFINITY,
        }
    }
}

impl Cut {
    pub(crate) fn at(cuts: &[Cut], vertex: u32) -> Cut {
        cuts.get(vertex as usize).copied().unwrap_or_default()
    }

    pub(crate) fn is_across(self, other: Cut) -> bool {
        let facing = (self.sides & (other.sides >> 1)) | ((self.sides >> 1) & other.sides);
        facing & EACH_FIRST != 0
    }

    pub(crate) fn is_apart(self, other: Cut) -> bool {
        self.cloth != other.cloth || self.is_across(other)
    }

    pub(crate) fn joined(self, other: Cut) -> Cut {
        let sides = self.sides | other.sides;
        let both = sides & (sides >> 1) & EACH_FIRST;
        Cut {
            cloth: self.cloth,
            sides: sides & !(both | both << 1),
            rides: self.rides,
            width: self.width.min(other.width),
        }
    }

    pub(crate) fn rides(self) -> bool {
        self.rides
    }

    pub(crate) fn width(self) -> f32 {
        self.width
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tailoring {
    told: Arc<Garments>,
    first: Vec<Option<u32>>,
    owner: Vec<u32>,
    cuts: Vec<Cut>,
    carried: Vec<bool>,
    stitches: Vec<Stitch>,
}

struct Sides {
    beside: Vec<(u32, usize)>,
    centres: [Vec3; 2],
    ends: Vec<Vec3>,
}

impl Sides {
    fn of(figure: &Figure<'_>, graph: &Graph, edges: &[Vec<u32>; 2], first: u32) -> Sides {
        let place = |vertex: u32| figure.vertices[vertex as usize].position;
        let mut side_of: FxHashMap<u32, Option<usize>> = FxHashMap::default();
        for (side, edge) in edges.iter().enumerate() {
            for &vertex in edge {
                side_of
                    .entry(vertex - first)
                    .and_modify(|known| *known = known.filter(|&known| known == side))
                    .or_insert(Some(side));
            }
        }
        let reached = graph.reach(side_of.keys().copied(), BESIDE_SLIT);
        let mut beside = Vec::new();
        let mut sums = [(Vec3::ZERO, 0.0f32); 2];
        for (at, source) in reached.source.iter().enumerate() {
            let Some(side) = side_of.get(source).copied().flatten() else {
                continue;
            };
            let vertex = first + at as u32;
            beside.push((vertex, side));
            sums[side].0 += place(vertex);
            sums[side].1 += 1.0;
        }
        let ends = edges.iter().flat_map(|edge| [edge.first(), edge.last()]);
        Sides {
            beside,
            centres: sums.map(|(sum, count)| sum / count.max(1.0)),
            ends: ends.flatten().map(|&vertex| place(vertex)).collect(),
        }
    }

    fn continues(&self, other: &Sides) -> bool {
        let mut ends = self.ends.iter();
        ends.any(|one| other.ends.iter().any(|end| end.distance(*one) <= MEETS))
    }

    fn runs_like(&self, other: &Sides) -> bool {
        let across = |sides: &Sides| sides.centres[1] - sides.centres[0];
        across(self).dot(across(other)) >= 0.0
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Stitch {
    garment: usize,
    vertices: Vec<u32>,
    host: u32,
    share: f32,
}

fn triangles<'f>(
    figure: &'f Figure<'_>,
    own: Range<u32>,
) -> impl Iterator<Item = &'f RestTriangle> {
    figure
        .triangles
        .iter()
        .filter(move |triangle| triangle.corners.iter().all(|corner| own.contains(corner)))
}

impl Tailoring {
    pub(crate) fn new(figure: &Figure<'_>, told: Garments) -> Tailoring {
        let garments = &told.garments;
        let count = figure.vertices.len();
        let mut tailoring = Tailoring {
            first: garments
                .iter()
                .map(|garment| {
                    let last = (garment.first + garment.count).checked_sub(1)?;
                    figure.index(VertexKey::new(garment.node, last))?;
                    figure.index(VertexKey::new(garment.node, garment.first))
                })
                .collect(),
            owner: vec![LONE; count],
            cuts: vec![Cut::default(); count],
            carried: vec![false; count],
            stitches: Vec::new(),
            told: Arc::new(told),
        };
        for index in 0..tailoring.garments().len() {
            for at in tailoring.range(index).into_iter().flatten() {
                tailoring.owner[at as usize] = index as u32;
                tailoring.cuts[at as usize].cloth = index as u32;
            }
        }
        tailoring.part_sides(figure);
        tailoring.settle_trims(figure);
        tailoring
    }

    pub(crate) fn told(&self) -> &Garments {
        &self.told
    }

    fn garments(&self) -> &[Garment] {
        &self.told.garments
    }

    fn range(&self, garment: usize) -> Option<Range<u32>> {
        let first = (*self.first.get(garment)?)?;
        Some(first..first + self.garments()[garment].count)
    }

    fn vertex(&self, garment: usize, vertex: u32) -> Option<u32> {
        let own = self.range(garment)?;
        (vertex < own.end - own.start).then_some(own.start + vertex)
    }

    fn host_of(&self, garment: usize) -> usize {
        let mut at = garment;
        for _ in 0..self.garments().len() {
            let held = &self.garments()[at];
            let host = held.holds.iter().find_map(|hold| match hold.to {
                HeldTo::Garment(host)
                    if hold.how == Holding::Fixed
                        && host != at
                        && hold.vertices.len() as f32 >= WHOLLY * held.count as f32 =>
                {
                    Some(host)
                }
                _ => None,
            });
            match host {
                Some(host) => at = host,
                None => break,
            }
        }
        at
    }

    fn part_sides(&mut self, figure: &Figure<'_>) {
        let told = Arc::clone(&self.told);
        let mut number = 0;
        for (index, garment) in told.garments.iter().enumerate() {
            let Some(own) = self.range(index).filter(|_| !garment.openings.is_empty()) else {
                continue;
            };
            let slits: Vec<[Vec<u32>; 2]> = garment
                .openings
                .iter()
                .map(|opening| {
                    opening.edges.each_ref().map(|edge| {
                        edge.iter()
                            .filter_map(|&vertex| self.vertex(index, vertex))
                            .collect()
                    })
                })
                .collect();
            for (slit, edges) in slits.iter().enumerate() {
                for (side, edge) in edges.iter().enumerate() {
                    for &vertex in edge {
                        self.mark(vertex, slit % OPENINGS, side);
                    }
                }
            }
            let graph = self.surface(figure, own.clone());
            let sides: Vec<Sides> = slits
                .iter()
                .map(|edges| Sides::of(figure, &graph, edges, own.start))
                .collect();
            for cut in &mut self.cuts[own.start as usize..own.end as usize] {
                cut.sides = 0;
            }
            let mut places: Vec<(usize, usize)> = Vec::new();
            for (at, side) in sides.iter().enumerate() {
                let along = (0..at).find(|&other| side.continues(&sides[other]));
                let (slit, turned) = match along {
                    Some(other) => {
                        let turned = usize::from(!side.runs_like(&sides[other]));
                        (places[other].0, places[other].1 ^ turned)
                    }
                    None => {
                        number += 1;
                        ((number - 1) % OPENINGS, 0)
                    }
                };
                places.push((slit, turned));
                for &(vertex, own) in &side.beside {
                    self.mark(vertex, slit, own ^ turned);
                }
            }
            for fastener in &garment.fasteners {
                let side = fastener.links.first().and_then(|link| {
                    let at = self.vertex(index, link.from)?;
                    Some(self.cuts[at as usize])
                });
                for &vertex in &fastener.shown {
                    if let (Some(side), Some(at)) = (side, self.vertex(index, vertex)) {
                        self.cuts[at as usize] = Cut {
                            rides: true,
                            ..side
                        };
                    }
                }
            }
        }
    }

    fn mark(&mut self, vertex: u32, slit: usize, side: usize) {
        let cut = &mut self.cuts[vertex as usize];
        *cut = cut.joined(Cut {
            sides: 1 << (2 * slit + side),
            ..*cut
        });
    }

    fn surface(&self, figure: &Figure<'_>, own: Range<u32>) -> Graph {
        let (first, count) = (own.start, own.end - own.start);
        let position = |at: u32| figure.vertices[at as usize].position;
        let mut links = Vec::new();
        for triangle in triangles(figure, own.clone()) {
            for side in 0..3 {
                let (a, b) = (triangle.corners[side], triangle.corners[(side + 1) % 3]);
                links.push((a - first, b - first, position(a).distance(position(b))));
            }
        }
        let grid = PointGrid::new(own.clone().map(|at| (at, position(at))), SAME * 4.0);
        for at in own {
            for other in grid.near(position(at), SAME) {
                let is_same = position(other).distance(position(at)) <= SAME;
                if other > at
                    && is_same
                    && !self.cuts[at as usize].is_across(self.cuts[other as usize])
                {
                    links.push((at - first, other - first, 0.0));
                }
            }
        }
        Graph::new(count as usize, links)
    }

    pub(crate) fn cuts(&self) -> &[Cut] {
        &self.cuts
    }

    pub(crate) fn is_cloth(&self, vertex: u32) -> bool {
        self.owner[vertex as usize] != LONE
    }

    pub(crate) fn outfits(&self) -> Vec<Vec<usize>> {
        let mut union = Union::new(self.garments().len());
        for (index, garment) in self.garments().iter().enumerate() {
            for hold in &garment.holds {
                if let (HeldTo::Garment(host), Holding::Fixed) = (hold.to, hold.how) {
                    union.join(index as u32, host as u32);
                }
            }
            for link in garment.fasteners.iter().flat_map(|held| &held.links) {
                union.join(index as u32, link.to.garment as u32);
            }
        }
        let (labels, count) = union.labels();
        let mut outfits = vec![Vec::new(); count];
        for (index, label) in labels.iter().enumerate() {
            if self.first[index].is_some() {
                outfits[*label as usize].push(index);
            }
        }
        outfits.retain(|outfit| !outfit.is_empty());
        outfits
    }

    pub(crate) fn garment(&self, garment: usize) -> &Garment {
        &self.garments()[garment]
    }

    pub(crate) fn largest(&self, outfit: &[usize]) -> Option<&Garment> {
        let garments = outfit.iter().map(|&garment| self.garment(garment));
        garments.max_by_key(|garment| garment.count)
    }

    pub(crate) fn members(&self, figure: &Figure<'_>, outfit: &[usize]) -> Vec<(u32, Role)> {
        let mut members = Vec::new();
        for &garment in outfit {
            let held = self.garment(garment);
            let first = members.len();
            members.extend(
                (0..held.count)
                    .filter_map(|vertex| Some((self.vertex(garment, vertex)?, Role::Free))),
            );
            for hold in &held.holds {
                if hold.to == HeldTo::Body && hold.how == Holding::Fixed {
                    for &vertex in &hold.vertices {
                        if let Some((_, role)) = members.get_mut(first + vertex as usize) {
                            *role = Role::Pinned;
                        }
                    }
                }
            }
        }
        for (vertex, role) in &mut members {
            if self.carried[*vertex as usize] {
                *role = Role::Pinned;
            }
        }
        self.leave_on_body(figure, &mut members);
        members.sort_unstable_by_key(|(vertex, _)| *vertex);
        members
    }

    fn leave_on_body(&self, figure: &Figure<'_>, members: &mut [(u32, Role)]) {
        let place = |vertex: u32| figure.vertices[vertex as usize].position;
        let free: Vec<(u32, Vec3)> = members
            .iter()
            .filter(|(_, role)| *role == Role::Free)
            .map(|&(vertex, _)| (vertex, place(vertex)))
            .collect();
        if free.len() * 2 > members.len() {
            return;
        }
        let free = PointGrid::new(free, BORDER);
        for (vertex, role) in members {
            let at = place(*vertex);
            let is_beside = |other: u32| place(other).distance(at) <= BORDER;
            let stays = self.carried[*vertex as usize] || !free.near(at, BORDER).any(is_beside);
            if *role == Role::Pinned && stays {
                *role = Role::Skinned;
            }
        }
    }

    pub(crate) fn clinging(&self) -> Vec<u32> {
        let mut clinging: Vec<u32> = Vec::new();
        for (index, garment) in self.garments().iter().enumerate() {
            let holds = garment.holds.iter();
            let close = holds.filter(|hold| matches!(hold.how, Holding::Clinging { .. }));
            let vertices = close.flat_map(|hold| &hold.vertices);
            clinging.extend(vertices.filter_map(|&vertex| self.vertex(index, vertex)));
        }
        clinging.sort_unstable();
        clinging.dedup();
        clinging
    }

    pub(crate) fn fasteners(&self) -> Vec<AssetFastener> {
        self.told
            .fasteners()
            .map(|fastener| AssetFastener {
                name: fastener.name.clone(),
                title: fastener.title.clone(),
                kind: fastener.kind,
                strength: fastener.strength,
            })
            .collect()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let garments = self.garments().iter();
        garments.map(|garment| garment.name.clone()).collect()
    }

    fn numbered(&self, garment: usize) -> impl Iterator<Item = (u32, &Fastener)> {
        let before: usize = self.garments()[..garment]
            .iter()
            .map(|garment| garment.fasteners.len())
            .sum();
        (before as u32..).zip(&self.garments()[garment].fasteners)
    }

    fn natural(&self, vertex: u32) -> Option<Vec3> {
        let garment = *self.owner.get(vertex as usize)?;
        let held = self.garments().get(garment as usize)?;
        let first = self.first[garment as usize]?;
        held.natural.get((vertex - first) as usize).copied()
    }

    fn fabric(&self, vertex: u32) -> Option<&Fabric> {
        let garment = *self.owner.get(vertex as usize)?;
        let held = self.garments().get(garment as usize)?;
        let first = self.first[garment as usize]?;
        let slot = held.fabric_of.get((vertex - first) as usize).copied();
        held.fabrics
            .get(usize::from(slot.unwrap_or(0)))
            .or(held.fabrics.first())
    }
}
