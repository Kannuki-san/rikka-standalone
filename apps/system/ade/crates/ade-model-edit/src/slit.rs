use glam::Vec3;
use rikka_mesh_build::cheapest_route;
use rikka_mesh_edit::{EdgeId, EditMesh, VertId};
use rikka_polymesh::{GroupedIndices, Polymesh, ordered};
use rikka_spatial::Polyline;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Told;
use crate::value::words;

const LEAST_GAP: f32 = 2e-4;
const THICKEST: f32 = 0.012;
const TURNED: f32 = 0.5;

pub(crate) struct Slit {
    pub(crate) mesh: Polymesh,
    pub(crate) sides: [Vec<u32>; 2],
}

pub(crate) fn slit(mesh: &Polymesh, line: &[u32], gap: f32) -> Told<Slit> {
    if line.len() < 2 {
        return Err("the cut needs at least one edge".to_owned());
    }
    let (line, back) = through(mesh, line);
    let line = &line[..];
    let lines: Vec<&[u32]> = std::iter::once(line).chain(back.as_deref()).collect();
    let mut cut = cut_open(mesh, &lines)?;
    let mut sides = sides_of(&cut, mesh, line)
        .ok_or("the line cuts nothing: it has to start or end at an open rim, or be longer")?;
    let behind = back.and_then(|back| sides_of(&cut, mesh, &back));
    let around = cut.point_faces();
    let centre = |face: usize| {
        let corners = cut.face(face);
        let count = corners.len() as f32;
        corners
            .map(|corner| cut.positions[cut.corner_verts[corner] as usize])
            .sum::<Vec3>()
            / count
    };
    let parting = |sides: &[Vec<u32>; 2]| -> Vec<(u32, Vec3)> {
        let mut moves = Vec::new();
        for (side, points) in sides.iter().enumerate() {
            let place = |at: usize| cut.positions[points[at] as usize];
            for (at, &point) in points.iter().enumerate() {
                if sides[1 - side][at] == point {
                    moves.push((point, Vec3::ZERO));
                    continue;
                }
                let along = place((at + 1).min(points.len() - 1)) - place(at.saturating_sub(1));
                let along = along.normalize_or_zero();
                let faces = around.get(point as usize).iter();
                let away: Vec3 = faces.map(|&face| centre(face as usize) - place(at)).sum();
                let away = away - along * away.dot(along);
                moves.push((point, away.normalize_or_zero()));
            }
        }
        moves
    };
    let front = parting(&sides);
    let leaning: f32 = front[..line.len()].iter().map(|(_, moved)| moved.x).sum();
    let mut moves: FxHashMap<u32, Vec3> = FxHashMap::default();
    for (point, moved) in front.into_iter().chain(behind.iter().flat_map(parting)) {
        *moves.entry(point).or_default() += moved;
    }
    for (point, moved) in moves {
        let moved = moved.normalize_or_zero() * gap.max(LEAST_GAP) * 0.5;
        cut.positions[point as usize] += moved;
        for key in &mut cut.shape_keys.keys {
            key.positions[point as usize] += moved;
        }
    }
    if leaning < 0.0 {
        sides.swap(0, 1);
    }
    Ok(Slit { mesh: cut, sides })
}

struct Turns<'m> {
    mesh: &'m Polymesh,
    around: GroupedIndices,
    normals: Vec<Vec3>,
    rims: FxHashSet<u32>,
    line: FxHashSet<u32>,
    turned: Vec<bool>,
}

impl<'m> Turns<'m> {
    fn of(mesh: &'m Polymesh, line: &[u32]) -> Turns<'m> {
        let edge_faces = mesh.edge_faces();
        let normals = mesh.point_normals();
        let place = |point: u32| mesh.positions[point as usize];
        let run = Polyline::new(line.iter().map(|&point| place(point)));
        let within: FxHashSet<u32> = line.iter().copied().collect();
        let is_turned = |point: u32| {
            let near = run.closest(place(point));
            !within.contains(&point)
                && near.is_some_and(|near| {
                    let ends = [near.segment, near.segment + 1].map(|at| line[at] as usize);
                    let facing = (normals[ends[0]] + normals[ends[1]]).normalize_or_zero();
                    near.distance <= THICKEST && normals[point as usize].dot(facing) < TURNED
                })
        };
        Turns {
            turned: (0..mesh.point_count() as u32).map(is_turned).collect(),
            rims: (0..mesh.edges.len())
                .filter(|&edge| edge_faces.get(edge).len() == 1)
                .flat_map(|edge| mesh.edges[edge])
                .collect(),
            around: mesh.point_edges(),
            line: within,
            normals,
            mesh,
        }
    }

    fn is_rim(&self, point: u32) -> bool {
        self.rims.contains(&point)
    }

    fn route(&self, from: u32, is_end: impl Fn(u32) -> bool) -> Option<Vec<u32>> {
        let is_open = |point: u32| point == from || is_end(point) || self.turned[point as usize];
        let cost = |edge: usize| {
            let ends = self.mesh.edges[edge];
            let is_line = ends.iter().all(|end| self.line.contains(end));
            let [one, other] = ends.map(|end| self.mesh.positions[end as usize]);
            (!is_line && ends.into_iter().all(is_open)).then_some(one.distance(other))
        };
        let route = cheapest_route(self.mesh, &self.around, &[from], &is_end, cost)?;
        let mut points = vec![from];
        for &edge in route.iter().rev() {
            let [a, b] = self.mesh.edges[edge as usize];
            points.push(if points.last() == Some(&a) { b } else { a });
        }
        (points.len() > 1).then_some(points)
    }

    fn back(&self, from: u32, to: u32) -> Option<Vec<u32>> {
        let place = |point: u32| self.mesh.positions[point as usize];
        self.route(from, |point| {
            let facing = self.normals[point as usize].dot(self.normals[to as usize]);
            let is_beneath = self.turned[point as usize]
                && facing < 0.0
                && place(point).distance(place(to)) <= THICKEST;
            point == to || is_beneath
        })
    }

    fn to_rim(&self, from: u32) -> Vec<u32> {
        let is_end = |point: u32| self.turned[point as usize] && self.is_rim(point);
        match self.is_rim(from) {
            true => Vec::new(),
            false => self.route(from, is_end).map_or_else(Vec::new, |mut route| {
                route.remove(0);
                route
            }),
        }
    }
}

fn through(mesh: &Polymesh, line: &[u32]) -> (Vec<u32>, Option<Vec<u32>>) {
    let turns = Turns::of(mesh, line);
    let (first, last) = (line[0], line[line.len() - 1]);
    let mut whole = turns.to_rim(first);
    whole.reverse();
    whole.extend(line);
    whole.extend(turns.to_rim(last));
    let back = match (turns.is_rim(whole[0]), turns.is_rim(whole[whole.len() - 1])) {
        (true, true) => None,
        (true, false) => turns.back(last, first),
        (false, _) => turns.back(first, last),
    };
    (whole, back)
}

fn cut_open(mesh: &Polymesh, lines: &[&[u32]]) -> Told<Polymesh> {
    let wanted: FxHashSet<[u32; 2]> = lines
        .iter()
        .flat_map(|line| line.windows(2))
        .map(|pair| ordered([pair[0], pair[1]]))
        .collect();
    let mut edit = EditMesh::from_polymesh(mesh).map_err(words)?;
    let verts: Vec<VertId> = edit.verts().collect();
    let mut open: Vec<[VertId; 2]> = Vec::new();
    for points in &mesh.edges {
        let points = ordered(*points);
        if wanted.contains(&points) {
            open.push(points.map(|point| verts[point as usize]));
        }
    }
    for &point in lines.iter().copied().flatten() {
        let vert = verts[point as usize];
        let own: Vec<EdgeId> = edit
            .vert_edges(vert)
            .filter(|&edge| {
                let ends = edit.edge_verts(edge);
                open.iter().any(|pair| {
                    let at = |vert: VertId| edit.position(vert);
                    let same = |one: VertId, other: VertId| at(one) == at(other);
                    (same(ends[0], pair[0]) && same(ends[1], pair[1]))
                        || (same(ends[0], pair[1]) && same(ends[1], pair[0]))
                })
            })
            .collect();
        edit.separate_vert(vert, &own, false).map_err(words)?;
    }
    let mut cut = edit.to_polymesh();
    cut.ensure_edges();
    Ok(cut)
}

fn sides_of(cut: &Polymesh, before: &Polymesh, line: &[u32]) -> Option<[Vec<u32>; 2]> {
    let copies: Vec<Vec<u32>> = line
        .iter()
        .map(|&point| {
            let at = before.positions[point as usize];
            let made = before.point_count() as u32..cut.point_count() as u32;
            std::iter::once(point)
                .chain(made.filter(|&copy| cut.positions[copy as usize] == at))
                .collect()
        })
        .collect();
    let joined: FxHashSet<[u32; 2]> = cut.edges.iter().map(|&edge| ordered(edge)).collect();
    let is_joined = |a: u32, b: u32| joined.contains(&ordered([a, b]));
    let middle = copies.iter().position(|copies| copies.len() == 2)?;
    let walk = |start: u32| -> Option<Vec<u32>> {
        let mut side = vec![start];
        for copies in &copies[middle + 1..] {
            let last = *side.last()?;
            side.push(copies.iter().copied().find(|&next| is_joined(last, next))?);
        }
        for copies in copies[..middle].iter().rev() {
            let first = side[0];
            let next = copies
                .iter()
                .copied()
                .find(|&next| is_joined(first, next))?;
            side.insert(0, next);
        }
        Some(side)
    };
    Some([walk(copies[middle][0])?, walk(copies[middle][1])?])
}
