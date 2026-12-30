use std::sync::Arc;

use glam::Vec3;
use rikka_model_core::{Bounds, HeldTo, Holding};
use rustc_hash::FxHashMap;

use super::{Stitch, Tailoring, triangles};
use crate::figure::{Figure, SAME};
use crate::geometry::{TriangleTree, Union, area, side_key};

const MAIN: f32 = 0.15;
const ON_CLOTH: f32 = 0.015;
const COINCIDES: f32 = 0.002;
const MOSTLY_ON: f32 = 0.75;
const NEAR: f32 = 0.05;
const SMALL: f32 = 0.06;
const SEWN_BAND: f32 = 0.004;
const SEWN_LEAST: f32 = 0.006;
const SEAM_GAP: f32 = 0.02;
const SEAM_BAND: f32 = 0.012;
const ROUND: f32 = 5.0;
const EDGES: f32 = 0.0;
const AREAS: f32 = 0.5;

struct Patch {
    vertices: Vec<u32>,
    triangles: Vec<[u32; 3]>,
    area: f32,
    width: f32,
    rims: Vec<Vec<u32>>,
}

#[derive(Clone, Copy)]
struct Near {
    distance: f32,
    under: u32,
}

struct Trim<'p> {
    patch: &'p Patch,
    is_main: bool,
    bounds: Bounds,
    near: Vec<Option<Near>>,
    closest: Option<Near>,
}

impl Trim<'_> {
    fn nearest(&self) -> f32 {
        self.closest.map_or(f32::INFINITY, |near| near.distance)
    }

    fn approach(&mut self, ground: &Ground, place: &impl Fn(u32) -> Vec3) {
        if !self.bounds.overlaps(&ground.bounds, NEAR) {
            return;
        }
        for (&vertex, near) in self.patch.vertices.iter().zip(&mut self.near) {
            let limit = near.map_or(NEAR, |near| near.distance);
            if let Some(hit) = ground.tree.nearest(place(vertex), limit) {
                *near = Some(Near {
                    distance: hit.distance,
                    under: ground.triangles[hit.triangle as usize][0],
                });
            }
        }
        let near = self.near.iter().flatten();
        self.closest = near
            .min_by(|one, other| one.distance.total_cmp(&other.distance))
            .copied();
    }

    fn seam(&self) -> Vec<u32> {
        let near: FxHashMap<u32, f32> = self
            .patch
            .vertices
            .iter()
            .zip(&self.near)
            .filter_map(|(&vertex, near)| Some((vertex, (*near)?.distance)))
            .collect();
        let distance = |vertex: &u32| near.get(vertex).copied().unwrap_or(NEAR);
        let mean = |rim: &[u32]| rim.iter().map(distance).sum::<f32>() / rim.len() as f32;
        let rims = self.patch.rims.iter();
        let mut seam = rims
            .filter(|rim| rim.iter().any(|vertex| distance(vertex) <= SEAM_GAP))
            .min_by(|one, other| mean(one).total_cmp(&mean(other)))
            .cloned()
            .unwrap_or_default();
        let closest = seam.iter().map(distance).fold(f32::INFINITY, f32::min);
        seam.retain(|vertex| distance(vertex) <= closest + SEAM_BAND);
        seam
    }

    fn lies_within(&self, distance: f32) -> bool {
        let near = self.near.iter().flatten();
        let on = near.filter(|near| near.distance <= distance).count();
        on as f32 >= MOSTLY_ON * self.patch.vertices.len() as f32
    }

    fn lies_on(&self) -> bool {
        self.bounds.longest() <= SMALL || self.lies_within(ON_CLOTH)
    }

    fn coincides(&self) -> bool {
        self.lies_within(COINCIDES)
    }
}

struct Ground {
    triangles: Vec<[u32; 3]>,
    tree: TriangleTree,
    bounds: Bounds,
}

impl Ground {
    fn new(triangles: Vec<[u32; 3]>, place: &impl Fn(u32) -> Vec3) -> Ground {
        let corners: Vec<[Vec3; 3]> = triangles.iter().map(|held| held.map(place)).collect();
        Ground {
            bounds: Bounds::from_points(corners.iter().flatten().copied()),
            tree: TriangleTree::new(corners),
            triangles,
        }
    }
}

impl Tailoring {
    pub(super) fn settle_trims(&mut self, figure: &Figure<'_>) {
        let count = self.garments().len();
        let patches: Vec<Vec<Patch>> = (0..count)
            .map(|garment| self.patches(figure, garment))
            .collect();
        let place = |vertex: u32| figure.vertices[vertex as usize].position;
        let bones: Vec<Bounds> = figure
            .along_bones()
            .into_iter()
            .map(|at| Bounds::from_points([at]))
            .collect();
        let largest: Vec<f32> = patches
            .iter()
            .map(|own| own.iter().map(|patch| patch.area).fold(0.0, f32::max))
            .collect();
        let is_main = |patch: &Patch, garment: usize| patch.area >= MAIN * largest[garment];
        let mut next = count as u32;
        for (garment, own) in patches.iter().enumerate() {
            let host = self.host_of(garment);
            let most = largest[garment];
            let first = own.iter().position(|patch| patch.area == most);
            let mut settled: Vec<[u32; 3]> = match host == garment {
                true => Vec::new(),
                false => patches[host]
                    .iter()
                    .filter(|patch| is_main(patch, host))
                    .flat_map(|patch| &patch.triangles)
                    .copied()
                    .collect(),
            };
            let pinned = self.pinned(garment);
            let mut trims: Vec<Trim<'_>> = Vec::new();
            for (at, patch) in own.iter().enumerate() {
                for &vertex in &patch.vertices {
                    self.cuts[vertex as usize].width = patch.width;
                }
                let is_pinned = |vertex: &u32| pinned.binary_search(vertex).is_ok();
                let bounds =
                    Bounds::from_points(patch.vertices.iter().map(|&vertex| place(vertex)));
                let is_worn =
                    bones.is_empty() || bones.iter().any(|bone| bounds.overlaps(bone, 0.0));
                let is_largest = host == garment && Some(at) == first;
                match is_largest || patch.vertices.iter().any(is_pinned) {
                    true => settled.extend(&patch.triangles),
                    false => trims.push(Trim {
                        patch,
                        is_main: host == garment && is_worn && is_main(patch, garment),
                        bounds,
                        near: vec![None; patch.vertices.len()],
                        closest: None,
                    }),
                }
            }
            while !trims.is_empty() {
                let ground = Ground::new(std::mem::take(&mut settled), &place);
                for trim in &mut trims {
                    trim.approach(&ground, &place);
                }
                let closest = (0..trims.len())
                    .min_by(|&one, &other| trims[one].nearest().total_cmp(&trims[other].nearest()));
                let within = |at: &usize| match trims[*at].is_main {
                    true => trims[*at].nearest() <= SEAM_GAP,
                    false => trims[*at].nearest().is_finite(),
                };
                let Some(trim) = closest
                    .filter(within)
                    .or_else(|| trims.iter().position(|trim| trim.is_main))
                    .map(|at| trims.swap_remove(at))
                else {
                    break;
                };
                settled.clone_from(&trim.patch.triangles);
                match (trim.is_main && !trim.coincides(), trim.lies_on()) {
                    (true, _) => {
                        self.sew_main(garment, &trim, next);
                        next += 1;
                    }
                    (false, true) if self.is_on_body(&trim, &pinned) => self.carry(&trim),
                    (false, true) => self.ride(&trim),
                    (false, false) => {
                        self.sew_on(garment, &trim, next);
                        next += 1;
                    }
                }
            }
            for trim in &trims {
                self.carry(trim);
            }
        }
        self.stitch_holds();
    }

    fn is_on_body(&self, trim: &Trim<'_>, pinned: &[u32]) -> bool {
        let near = || trim.near.iter().flatten();
        let on_body = near().filter(|near| {
            self.carried[near.under as usize] || pinned.binary_search(&near.under).is_ok()
        });
        on_body.count() * 2 > near().count()
    }

    fn carry(&mut self, trim: &Trim<'_>) {
        self.ride(trim);
        for &vertex in &trim.patch.vertices {
            self.cuts[vertex as usize].rides = true;
            self.carried[vertex as usize] = true;
        }
    }

    fn ride(&mut self, trim: &Trim<'_>) {
        let fallback = trim.near.iter().flatten().next();
        for (&vertex, near) in trim.patch.vertices.iter().zip(&trim.near) {
            let Some(near) = near.as_ref().or(fallback) else {
                continue;
            };
            let under = self.cuts[near.under as usize];
            let cut = &mut self.cuts[vertex as usize];
            cut.cloth = under.cloth;
            if !cut.rides {
                cut.sides = under.sides;
            }
            cut.rides = true;
        }
    }

    fn sew_main(&mut self, garment: usize, trim: &Trim<'_>, cloth: u32) {
        let host = trim
            .closest
            .map(|near| self.cuts[near.under as usize].cloth);
        for &vertex in &trim.patch.vertices {
            self.cuts[vertex as usize].cloth = cloth;
        }
        let vertices = trim.seam();
        if let (Some(host), false) = (host, vertices.is_empty()) {
            self.stitches.push(Stitch {
                garment,
                vertices,
                host,
                share: EDGES,
            });
        }
    }

    fn sew_on(&mut self, garment: usize, trim: &Trim<'_>, cloth: u32) {
        let Some(closest) = trim.closest else {
            return;
        };
        let host = self.cuts[closest.under as usize].cloth;
        let reach = (closest.distance + SEWN_BAND).max(SEWN_LEAST);
        let mut sewn = Vec::new();
        for (&vertex, near) in trim.patch.vertices.iter().zip(&trim.near) {
            self.cuts[vertex as usize].cloth = cloth;
            if near.is_some_and(|near| near.distance <= reach) {
                sewn.push(vertex);
            }
        }
        self.stitches.push(Stitch {
            garment,
            vertices: sewn,
            host,
            share: EDGES,
        });
    }

    fn pinned(&self, garment: usize) -> Vec<u32> {
        let holds = self.garment(garment).holds.iter();
        let mut pinned: Vec<u32> = holds
            .filter(|hold| hold.to == HeldTo::Body && hold.how == Holding::Fixed)
            .flat_map(|hold| &hold.vertices)
            .filter_map(|&vertex| self.vertex(garment, vertex))
            .collect();
        pinned.sort_unstable();
        pinned
    }

    fn stitch_holds(&mut self) {
        let told = Arc::clone(&self.told);
        for (garment, held) in told.garments.iter().enumerate() {
            if self.host_of(garment) != garment {
                continue;
            }
            for hold in &held.holds {
                if let (HeldTo::Garment(host), Holding::Fixed) = (hold.to, hold.how) {
                    let vertices = hold
                        .vertices
                        .iter()
                        .filter_map(|&vertex| self.vertex(garment, vertex));
                    self.stitches.push(Stitch {
                        garment,
                        vertices: vertices.collect(),
                        host: self.host_of(host) as u32,
                        share: AREAS,
                    });
                }
            }
        }
    }

    fn patches(&self, figure: &Figure<'_>, garment: usize) -> Vec<Patch> {
        let Some(own) = self.range(garment) else {
            return Vec::new();
        };
        let first = own.start;
        let graph = self.surface(figure, own.clone());
        let (labels, count) = graph.components();
        let mut patches: Vec<Patch> = (0..count)
            .map(|_| Patch {
                vertices: Vec::new(),
                triangles: Vec::new(),
                area: 0.0,
                width: f32::INFINITY,
                rims: Vec::new(),
            })
            .collect();
        for (at, &label) in labels.iter().enumerate() {
            patches[label as usize].vertices.push(first + at as u32);
        }
        for triangle in triangles(figure, own) {
            let label = labels[(triangle.corners[0] - first) as usize];
            let patch = &mut patches[label as usize];
            patch.triangles.push(triangle.corners);
            patch.area += area(figure.corners(triangle));
        }
        patches.retain(|patch| !patch.triangles.is_empty());
        for patch in &mut patches {
            let outline = Outline::of(figure, patch);
            patch.width = outline.width(figure, patch);
            patch.rims = outline.rims(patch);
        }
        patches
    }
}

struct Outline {
    points: Vec<u32>,
    count: usize,
    sides: Vec<[u32; 2]>,
}

impl Outline {
    fn of(figure: &Figure<'_>, patch: &Patch) -> Outline {
        let (points, count) = figure.weld(&patch.vertices, &[], SAME);
        let mut met: FxHashMap<(u32, u32), (u32, [u32; 2])> = FxHashMap::default();
        for triangle in &patch.triangles {
            let corners = triangle.map(|corner| slot(patch, corner));
            for side in 0..3 {
                let (one, other) = (corners[side], corners[(side + 1) % 3]);
                let met = met
                    .entry(side_key(points[one], points[other]))
                    .or_insert((0, [one as u32, other as u32]));
                met.0 += 1;
            }
        }
        let mut sides: Vec<[u32; 2]> = met
            .into_values()
            .filter(|(count, _)| *count == 1)
            .map(|(_, side)| side)
            .collect();
        sides.sort_unstable();
        Outline {
            points,
            count,
            sides,
        }
    }

    fn rims(&self, patch: &Patch) -> Vec<Vec<u32>> {
        let mut union = Union::new(self.count);
        let mut is_rim = vec![false; self.count];
        for side in &self.sides {
            let [one, other] = side.map(|at| self.points[at as usize]);
            union.join(one, other);
            is_rim[one as usize] = true;
            is_rim[other as usize] = true;
        }
        let (labels, count) = union.labels();
        let mut rims = vec![Vec::new(); count];
        for (&vertex, &point) in patch.vertices.iter().zip(&self.points) {
            if is_rim[point as usize] {
                rims[labels[point as usize] as usize].push(vertex);
            }
        }
        rims.retain(|rim| !rim.is_empty());
        rims
    }

    fn width(&self, figure: &Figure<'_>, patch: &Patch) -> f32 {
        let place = |at: u32| {
            let vertex = patch.vertices[at as usize];
            figure.vertices[vertex as usize].position
        };
        let rim: f32 = self
            .sides
            .iter()
            .map(|[one, other]| place(*one).distance(place(*other)))
            .sum();
        match rim > 0.0 {
            true => 2.0 * patch.area / rim,
            false => {
                let places = (0..patch.vertices.len() as u32).map(place);
                patch.area / (ROUND * Bounds::from_points(places).longest())
            }
        }
    }
}

fn slot(patch: &Patch, vertex: u32) -> usize {
    patch
        .vertices
        .binary_search(&vertex)
        .expect("a patch lists the corners of its triangles")
}
