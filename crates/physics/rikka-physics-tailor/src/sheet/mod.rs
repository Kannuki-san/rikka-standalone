mod cluster;
mod envelope;
mod orient;
mod refine;

use glam::Vec3;

use crate::cloth_settings::Role;
use crate::figure::Figure;
use crate::geometry::{PointGrid, Shell, area, is_proper};
use crate::proxy::{Proxy, UNMAPPED};
use crate::tailoring::Cut;
use cluster::Clusters;
use envelope::Envelope;

const TOPOLOGY: f32 = 1.75;
const NO_SEED: u32 = u32::MAX;

pub(crate) struct Sheet {
    members: Vec<u32>,
    seed_of: Vec<u32>,
    seeds: Vec<([u32; 3], f32)>,
    clusters: Clusters,
    start: f32,
    envelope: Option<Envelope>,
}

impl Sheet {
    pub(crate) fn new(
        figure: &Figure<'_>,
        members: &[u32],
        roles: &[Role],
        cuts: &[Cut],
    ) -> Option<Sheet> {
        let same = figure.same_distance();
        let cut_of = |vertex: u32| Cut::at(cuts, vertex);
        let cloth: Vec<u32> = members
            .iter()
            .copied()
            .filter(|&member| !cut_of(member).rides())
            .collect();
        let (seeds_of_cloth, count) = figure.weld(&cloth, cuts, same);
        let mut slot = vec![NO_SEED; figure.vertices.len()];
        for (member, seed) in cloth.iter().zip(&seeds_of_cloth) {
            slot[*member as usize] = *seed;
        }
        let seed_of: Vec<u32> = members
            .iter()
            .map(|&member| slot[member as usize])
            .collect();
        let mut positions = vec![Vec3::ZERO; count];
        let mut counts = vec![0u32; count];
        let mut pinned = vec![false; count];
        let mut held: Vec<Option<Cut>> = vec![None; count];
        for (member, seed) in cloth.iter().zip(&seeds_of_cloth) {
            positions[*seed as usize] += figure.vertices[*member as usize].position;
            counts[*seed as usize] += 1;
            pinned[*seed as usize] |= roles[*member as usize] == Role::Pinned;
            let cut = cut_of(*member);
            let held = &mut held[*seed as usize];
            *held = Some(held.map_or(cut, |held| held.joined(cut)));
        }
        for (position, count) in positions.iter_mut().zip(&counts) {
            *position /= (*count).max(1) as f32;
        }
        let seeds: Vec<([u32; 3], f32)> = figure
            .triangles
            .iter()
            .map(|triangle| triangle.corners.map(|corner| slot[corner as usize]))
            .filter(|mapped| {
                !mapped.contains(&NO_SEED) && is_proper(mapped.map(|seed| positions[seed as usize]))
            })
            .map(|mapped| (mapped, area(mapped.map(|seed| positions[seed as usize]))))
            .collect();
        if seeds.is_empty() {
            return None;
        }
        let triangles: Vec<[u32; 3]> = seeds.iter().map(|(corners, _)| *corners).collect();
        Some(Sheet {
            members: members.to_vec(),
            seed_of,
            clusters: Clusters::new(
                positions,
                pinned,
                held.into_iter().map(Option::unwrap_or_default).collect(),
                &triangles,
            ),
            seeds,
            start: same * 2.0,
            envelope: None,
        })
    }

    pub(crate) fn reduce(&mut self, spacing: f32, body: &Shell) {
        self.clusters.reduce(self.start, spacing * TOPOLOGY);
        self.envelope = Some(Envelope::build(
            self.clusters.finish(),
            &self.seeds,
            spacing * TOPOLOGY,
            spacing,
            body,
        ));
    }

    pub(crate) fn count(&self) -> usize {
        self.envelope
            .as_ref()
            .map_or(0, |envelope| envelope.positions.len())
    }

    pub(crate) fn proxy(self, figure: &Figure<'_>, spreads: &[f32], cuts: &[Cut]) -> Option<Proxy> {
        let envelope = self.envelope?;
        if envelope.triangles.is_empty() {
            return None;
        }
        let count = envelope.positions.len();
        let mut proxy = Proxy {
            positions: envelope.positions,
            pinned: envelope.pinned,
            cuts: envelope.cuts,
            between: envelope.blended,
            torn: envelope.torn,
            radius: vec![0.0; count],
            triangles: envelope.triangles,
            ..Proxy::default()
        };
        let grid = PointGrid::new(
            proxy
                .positions
                .iter()
                .enumerate()
                .map(|(index, position)| (index as u32, *position)),
            0.02,
        );
        proxy.vertex_map =
            self.members
                .iter()
                .zip(&self.seed_of)
                .map(|(member, seed)| {
                    let cluster = envelope.index.get(*seed as usize).copied();
                    let target = match cluster.unwrap_or(UNMAPPED) {
                        UNMAPPED => {
                            proxy.unmapped.push(*member);
                            let cut = Cut::at(cuts, *member);
                            grid.nearest(figure.vertices[*member as usize].position, |index| {
                                match cut.is_apart(proxy.cuts[index as usize]) {
                                    true => Vec3::INFINITY,
                                    false => proxy.positions[index as usize],
                                }
                            })
                            .unwrap_or(0)
                        }
                        target => target,
                    };
                    (*member, target)
                })
                .collect();
        proxy.unmapped.sort_unstable();
        proxy.gather(figure, spreads);
        proxy.blend();
        proxy.spread_mass();
        Some(proxy)
    }
}
