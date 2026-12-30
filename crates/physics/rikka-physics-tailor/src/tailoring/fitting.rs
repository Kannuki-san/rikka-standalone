use glam::Vec3;
use rikka_model_core::{Fabric, Holding};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Tailoring;
use crate::asset::{Bend, Cling, Edge, EdgeKind, Particle, Tie};
use crate::figure::Figure;
use crate::geometry::{TriangleTree, side_key};
use crate::preset::usable_bend;
use crate::proxy::{Proxy, UNMAPPED};

const TRIANGLE_NET: f32 = 0.866;
const LEAST_RATIO: f32 = 1.0 / 3.0;
const MOST_RATIO: f32 = 3.0;
const FLATTEST: f32 = 1e-3;
const SHORTEST: f32 = 1e-3;
const LIGHTEST: f32 = 1e-5;
const HALF: f32 = 0.5;

#[derive(Clone, Copy)]
struct Cloth {
    weight: f32,
    stretch: f32,
    bend: f32,
    friction: f32,
}

pub(crate) struct Fitting<'f, 'm> {
    figure: &'f Figure<'m>,
    tailoring: &'f Tailoring,
    outfit: &'f [usize],
    particle_of: FxHashMap<u32, u32>,
    particle_under: FxHashMap<u32, u32>,
    homes: Vec<Vec<u32>>,
    cloths: Vec<Cloth>,
    main: Fabric,
}

fn lengths(edges: &[Edge]) -> FxHashMap<(u32, u32), f32> {
    edges
        .iter()
        .map(|edge| (side_key(edge.ends[0], edge.ends[1]), edge.rest))
        .collect()
}

impl<'f, 'm> Fitting<'f, 'm> {
    pub(crate) fn new(
        figure: &'f Figure<'m>,
        tailoring: &'f Tailoring,
        outfit: &'f [usize],
        proxy: &Proxy,
    ) -> Fitting<'f, 'm> {
        let particle_of: FxHashMap<u32, u32> = proxy
            .vertex_map
            .iter()
            .copied()
            .filter(|(vertex, particle)| {
                *particle != UNMAPPED && proxy.unmapped.binary_search(vertex).is_err()
            })
            .collect();
        let main = tailoring
            .largest(outfit)
            .and_then(|garment| garment.fabrics.first())
            .copied()
            .unwrap_or(Fabric::COTTON);
        let mut homes = vec![Vec::new(); proxy.len()];
        let mut sums = vec![([0.0f32; 4], 0.0f32); proxy.len()];
        for (&vertex, &particle) in proxy
            .vertex_map
            .iter()
            .filter(|(vertex, _)| particle_of.contains_key(vertex))
            .map(|(vertex, particle)| (vertex, particle))
        {
            homes[particle as usize].push(vertex);
            let fabric = tailoring.fabric(vertex).unwrap_or(&main);
            let (sum, count) = &mut sums[particle as usize];
            let held = [fabric.weight, fabric.stretch, fabric.bend, fabric.friction];
            for (sum, held) in sum.iter_mut().zip(held) {
                *sum += held;
            }
            *count += 1.0;
        }
        for (particle, [one, other]) in &proxy.between {
            let (one, other) = (sums[*one as usize], sums[*other as usize]);
            let blended = std::array::from_fn(|at| one.0[at] + other.0[at]);
            sums[*particle as usize] = (blended, one.1 + other.1);
        }
        let cloths = sums
            .into_iter()
            .map(|(sum, count)| {
                let [weight, stretch, bend, friction] = match count > 0.0 {
                    true => sum.map(|sum| sum / count),
                    false => [main.weight, main.stretch, main.bend, main.friction],
                };
                Cloth {
                    weight,
                    stretch,
                    bend,
                    friction,
                }
            })
            .collect();
        Fitting {
            figure,
            tailoring,
            outfit,
            particle_of,
            particle_under: proxy.vertex_map.iter().copied().collect(),
            homes,
            cloths,
            main,
        }
    }

    pub(crate) fn relax(&self, proxy: &Proxy, edges: &mut [Edge]) {
        let around = self.around(proxy);
        for edge in edges {
            let [one, other] = edge.ends.map(|end| end as usize);
            let along = proxy.positions[other] - proxy.positions[one];
            let mut near: Vec<u32> = around[one].iter().chain(&around[other]).copied().collect();
            near.sort_unstable();
            near.dedup();
            let (mut sum, mut total) = (0.0f32, 0.0f32);
            for triangle in near {
                if let Some((ratio, weight)) = self.ratio(triangle, along) {
                    sum += ratio * weight;
                    total += weight;
                }
            }
            if total > 0.0 {
                edge.rest = (edge.rest * sum / total).max(SHORTEST);
            }
            let stretch = (self.cloths[one].stretch + self.cloths[other].stretch) * 0.5;
            edge.stiffness = Some(stretch * TRIANGLE_NET);
        }
    }

    fn around(&self, proxy: &Proxy) -> Vec<Vec<u32>> {
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); proxy.len()];
        let has_shape = |garment: &usize| !self.tailoring.garment(*garment).natural.is_empty();
        if !self.outfit.iter().any(has_shape) {
            return around;
        }
        for (index, triangle) in self.figure.triangles.iter().enumerate() {
            let mut homes = triangle
                .corners
                .map(|corner| self.particle_of.get(&corner).copied().unwrap_or(UNMAPPED));
            homes.sort_unstable();
            for (at, home) in homes.iter().enumerate() {
                if *home != UNMAPPED && (at == 0 || homes[at - 1] != *home) {
                    around[*home as usize].push(index as u32);
                }
            }
        }
        for (particle, [one, other]) in &proxy.between {
            let both: Vec<u32> = around[*one as usize]
                .iter()
                .chain(&around[*other as usize])
                .copied()
                .collect();
            around[*particle as usize] = both;
        }
        around
    }

    fn ratio(&self, triangle: u32, along: Vec3) -> Option<(f32, f32)> {
        let triangle = &self.figure.triangles[triangle as usize];
        let [a, b, c] = self.figure.corners(triangle);
        let [Some(na), Some(nb), Some(nc)] = triangle
            .corners
            .map(|corner| self.tailoring.natural(corner))
        else {
            return None;
        };
        let (one, other) = (b - a, c - a);
        let (d00, d01, d11) = (one.dot(one), one.dot(other), other.dot(other));
        let determinant = d00 * d11 - d01 * d01;
        if determinant <= FLATTEST * d00 * d11 {
            return None;
        }
        let (r0, r1) = (one.dot(along), other.dot(along));
        let first = (d11 * r0 - d01 * r1) / determinant;
        let second = (d00 * r1 - d01 * r0) / determinant;
        let within = (one * first + other * second).length();
        let natural = ((nb - na) * first + (nc - na) * second).length();
        let share = within / along.length().max(f32::MIN_POSITIVE);
        let ratio = natural / within.max(f32::MIN_POSITIVE);
        (LEAST_RATIO..=MOST_RATIO)
            .contains(&ratio)
            .then(|| (ratio, determinant.sqrt() * share * share))
    }

    pub(crate) fn fold(&self, bends: &mut [Bend], edges: &[Edge]) {
        let lengths = lengths(edges);
        for bend in bends {
            let length = |one: u32, other: u32| lengths.get(&side_key(one, other)).copied();
            let [h0, h1] = bend.hinge;
            let [w0, w1] = bend.wings;
            if let (Some(hinge), Some(a), Some(b), Some(c), Some(d)) = (
                length(h0, h1),
                length(h0, w0),
                length(h1, w0),
                length(h0, w1),
                length(h1, w1),
            ) {
                *bend = bend.sized(hinge, [a, b], [c, d]);
            }
            let stiff = (self.cloths[h0 as usize].bend + self.cloths[h1 as usize].bend) * 0.5;
            bend.scale = usable_bend(stiff) / usable_bend(self.main.bend);
        }
    }

    pub(crate) fn weigh(&self, proxy: &Proxy, particles: &mut [Particle]) {
        for ((particle, cloth), homes) in particles.iter_mut().zip(&self.cloths).zip(&self.homes) {
            particle.friction = Some(cloth.friction);
            particle.garment = homes
                .first()
                .map(|&vertex| self.tailoring.owner[vertex as usize]);
        }
        for (particle, [one, _]) in &proxy.between {
            particles[*particle as usize].garment = particles[*one as usize].garment;
        }
        for ((particle, cloth), area) in particles.iter_mut().zip(&self.cloths).zip(&proxy.area) {
            particle.mass = (area * cloth.weight).max(LIGHTEST);
        }
        for (garment, hold) in self.holds() {
            let Holding::Clinging { pressure, peel } = hold.how else {
                continue;
            };
            let vertices: Vec<u32> = hold
                .vertices
                .iter()
                .filter_map(|&vertex| self.tailoring.vertex(garment, vertex))
                .collect();
            let mut held: FxHashSet<u32> = self.held(&vertices, HALF).into_iter().collect();
            for (particle, [one, other]) in &proxy.between {
                if held.contains(one) && held.contains(other) {
                    held.insert(*particle);
                }
            }
            for particle in held {
                particles[particle as usize].cling = Some(Cling {
                    pressure,
                    peel,
                    area: proxy.area[particle as usize],
                });
            }
        }
    }

    fn holds(&self) -> impl Iterator<Item = (usize, &rikka_model_core::Hold)> {
        self.outfit.iter().flat_map(|&garment| {
            let holds = &self.tailoring.garment(garment).holds;
            holds.iter().map(move |hold| (garment, hold))
        })
    }

    fn held(&self, vertices: &[u32], share: f32) -> Vec<u32> {
        let mut counts: FxHashMap<u32, usize> = FxHashMap::default();
        for &vertex in vertices {
            if let Some(particle) = self.particle_of.get(&vertex) {
                *counts.entry(*particle).or_default() += 1;
            }
        }
        let mut held: Vec<u32> = counts
            .into_iter()
            .filter(|(particle, count)| {
                *count as f32 >= share * self.homes[*particle as usize].len() as f32
            })
            .map(|(particle, _)| particle)
            .collect();
        held.sort_unstable();
        held
    }

    fn particle(&self, garment: usize, vertex: u32) -> Option<u32> {
        let vertex = self.tailoring.vertex(garment, vertex)?;
        let under = self.particle_under.get(&vertex);
        self.particle_of.get(&vertex).or(under).copied()
    }

    pub(crate) fn sew(&self, proxy: &Proxy, edges: &mut Vec<Edge>) {
        let mut joined: FxHashSet<(u32, u32)> = edges
            .iter()
            .map(|edge| side_key(edge.ends[0], edge.ends[1]))
            .collect();
        for &[one, other] in &proxy.torn {
            if joined.insert(side_key(one, other)) {
                let [from, to] = [one, other].map(|end| proxy.positions[end as usize]);
                let rest = from.distance(to).max(SHORTEST);
                edges.push(Edge::new([one, other], rest, EdgeKind::Structural));
            }
        }
        let place = |corner: u32| proxy.positions[corner as usize];
        let mut hosts: FxHashMap<u32, (Vec<[u32; 3]>, TriangleTree)> = FxHashMap::default();
        for stitch in &self.tailoring.stitches {
            if !self.outfit.contains(&stitch.garment) {
                continue;
            }
            let is_host = |particle: u32| proxy.cuts[particle as usize].cloth == stitch.host;
            let (ground, tree) = hosts.entry(stitch.host).or_insert_with(|| {
                let own = proxy.triangles.iter().copied();
                let ground: Vec<[u32; 3]> = own
                    .filter(|corners| corners.iter().any(|&corner| is_host(corner)))
                    .collect();
                let tree = TriangleTree::new(ground.iter().map(|held| held.map(place)).collect());
                (ground, tree)
            });
            let mut sewn = self.held(&stitch.vertices, stitch.share);
            if sewn.is_empty() {
                sewn = self.held(&stitch.vertices, 0.0);
            }
            for particle in sewn {
                if is_host(particle) {
                    continue;
                }
                let at = place(particle);
                let cut = proxy.cuts[particle as usize];
                let nearest = tree.nearest_where(at, f32::INFINITY, |triangle| {
                    let mut corners = ground[triangle as usize].iter();
                    !corners.any(|&corner| cut.is_across(proxy.cuts[corner as usize]))
                });
                let Some(nearest) = nearest else {
                    continue;
                };
                for corner in ground[nearest.triangle as usize] {
                    let ends = [particle.min(corner), particle.max(corner)];
                    if particle != corner && joined.insert(side_key(particle, corner)) {
                        let rest = at.distance(place(corner));
                        edges.push(Edge::new(ends, rest.max(SHORTEST), EdgeKind::Structural));
                    }
                }
            }
        }
    }

    pub(crate) fn gather(&self, proxy: &Proxy, edges: &mut Vec<Edge>) {
        let lengths = lengths(edges);
        let mut bands = Vec::new();
        for &garment in self.outfit {
            for elastic in &self.tailoring.garment(garment).elastics {
                let mut line: Vec<u32> = elastic
                    .path
                    .iter()
                    .filter_map(|&vertex| self.particle(garment, vertex))
                    .collect();
                line.dedup();
                for pair in line.windows(2) {
                    let ends = [pair[0].min(pair[1]), pair[0].max(pair[1])];
                    let modelled = || {
                        proxy.positions[ends[0] as usize]
                            .distance(proxy.positions[ends[1] as usize])
                    };
                    let known = lengths.get(&side_key(pair[0], pair[1])).copied();
                    let natural = known.unwrap_or_else(modelled);
                    let rest = (natural * elastic.relaxed).max(SHORTEST);
                    bands.push(Edge {
                        stiffness: Some(elastic.tension / rest),
                        ..Edge::new(ends, rest, EdgeKind::Elastic)
                    });
                }
            }
        }
        edges.extend(bands);
    }

    pub(crate) fn ties(&self, proxy: &Proxy) -> Vec<Tie> {
        let mut ties: Vec<(Tie, f32)> = Vec::new();
        for &garment in self.outfit {
            for (number, fastener) in self.tailoring.numbered(garment) {
                let first = ties.len();
                for link in &fastener.links {
                    let ends = (
                        self.particle(garment, link.from),
                        self.particle(link.to.garment, link.to.vertex),
                    );
                    let (Some(one), Some(other)) = ends else {
                        continue;
                    };
                    if one == other {
                        continue;
                    }
                    let ends = [one.min(other), one.max(other)];
                    let modelled =
                        proxy.positions[one as usize].distance(proxy.positions[other as usize]);
                    let rest = link.gap.unwrap_or(modelled).max(SHORTEST);
                    match ties[first..].iter_mut().find(|(tie, _)| tie.ends == ends) {
                        Some((tie, count)) => {
                            tie.at = (tie.at * *count + link.at) / (*count + 1.0);
                            tie.rest = tie.rest.min(rest);
                            *count += 1.0;
                        }
                        None => ties.push((
                            Tie {
                                ends,
                                rest,
                                fastener: number,
                                at: link.at,
                            },
                            1.0,
                        )),
                    }
                }
            }
        }
        ties.into_iter().map(|(tie, _)| tie).collect()
    }
}
