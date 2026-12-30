use glam::Vec3;
use rikka_mesh_build::{cheapest_route, edge_loop};
use rikka_polymesh::Polymesh;
use rikka_spatial::closest_point_on_segment;
use rikka_uv_unwrap::seam_through;
use rustc_hash::FxHashMap;

use crate::Told;
use crate::mesh::nearest_edge;
use crate::wheres::{nearest_point, nearest_rim};

const STRAIGHT: f32 = 0.01;

pub(crate) struct Line<'a> {
    pub(crate) path: Option<&'a [Vec3]>,
    pub(crate) around: Option<Vec3>,
    pub(crate) along: Option<Vec3>,
}

impl Line<'_> {
    pub(crate) fn edges(&self, mesh: &Polymesh) -> Told<Vec<u32>> {
        let mut edges = Vec::new();
        if let Some(path) = self.path {
            edges = seam_through(mesh, &points_at(mesh, path))
                .ok_or("`path` leaps between separate pieces")?;
        }
        if let Some(around) = self.around {
            let edge = nearest_edge(mesh, around, self.along).ok_or("no edge lies there")?;
            edges.extend(edge_loop(mesh, edge));
        }
        Ok(edges)
    }

    pub(crate) fn points(&self, mesh: &Polymesh) -> Told<(Vec<u32>, bool)> {
        let stops = self.path.map(|path| points_at(mesh, path));
        let mut edges = match &stops {
            Some(stops) => straight(mesh, stops).ok_or("`path` leaps between separate pieces")?,
            None => Vec::new(),
        };
        let loops = Line {
            path: None,
            ..*self
        };
        edges.extend(loops.edges(mesh)?);
        let start = stops.and_then(|stops| stops.first().copied());
        in_order(mesh, &edges, start)
    }
}

fn straight(mesh: &Polymesh, stops: &[u32]) -> Option<Vec<u32>> {
    let around = mesh.point_edges();
    let place = |point: u32| mesh.positions[point as usize];
    let mut path = Vec::new();
    for pair in stops.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let cost = |edge: usize| {
            let [one, other] = mesh.edges[edge].map(place);
            let middle = (one + other) * 0.5;
            let aside = closest_point_on_segment(middle, place(from), place(to))
                .point
                .distance(middle);
            Some(one.distance(other) * (1.0 + aside / STRAIGHT))
        };
        let is_end = |point: u32| point == to;
        path.extend(cheapest_route(mesh, &around, &[from], is_end, cost)?);
    }
    Some(path)
}

fn points_at(mesh: &Polymesh, path: &[Vec3]) -> Vec<u32> {
    path.iter()
        .filter_map(|&at| nearest_point(mesh, at, |_| true))
        .map(|point| point as u32)
        .collect()
}

pub(crate) fn rim_points(mesh: &Polymesh, at: Vec3) -> Told<(Vec<u32>, bool)> {
    let rim = nearest_rim(mesh, at).ok_or("the part has no open rim")?;
    Ok((rim.points, rim.closed))
}

fn in_order(mesh: &Polymesh, edges: &[u32], start: Option<u32>) -> Told<(Vec<u32>, bool)> {
    let mut around: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    let mut listed: Vec<[u32; 2]> = edges
        .iter()
        .map(|&edge| mesh.edges[edge as usize])
        .collect();
    listed.sort_unstable();
    listed.dedup();
    for &[a, b] in &listed {
        around.entry(a).or_default().push(b);
        around.entry(b).or_default().push(a);
    }
    if around.values().any(|next| next.len() > 2) {
        return Err("the line crosses itself".to_owned());
    }
    let is_end = |point: &u32| around.get(point).is_some_and(|next| next.len() == 1);
    let ends = || around.keys().copied().filter(is_end);
    let closed = ends().next().is_none();
    let first = start
        .filter(|point| closed || is_end(point))
        .or_else(|| ends().min())
        .or_else(|| listed.first().map(|edge| edge[0]))
        .ok_or("give `path`, `around` or `rim`")?;
    let mut points = vec![first];
    let mut before = first;
    let mut here = first;
    while let Some(&next) = around
        .get(&here)
        .and_then(|next| next.iter().find(|&&next| next != before))
    {
        if next == first {
            break;
        }
        points.push(next);
        (before, here) = (here, next);
    }
    match points.len() == around.len() {
        true => Ok((points, closed)),
        false => Err("the line falls into pieces".to_owned()),
    }
}
