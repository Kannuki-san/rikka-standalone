use glam::Vec3;

use crate::frame::particle_normals;
use crate::geometry::sides_of;

const ROUNDEST: f32 = 0.2;

pub(crate) fn refine(
    positions: &mut Vec<Vec3>,
    pinned: &mut Vec<bool>,
    triangles: &mut Vec<[u32; 3]>,
    longest: f32,
    most: usize,
) -> Vec<[u32; 2]> {
    let normals = particle_normals(positions, triangles);
    let sides = sides_of(triangles);
    let mut long: Vec<(f32, (u32, u32))> = sides
        .iter()
        .filter(|(_, beside)| beside.len() <= 2)
        .map(|(&(a, b), _)| {
            let length = positions[a as usize].distance(positions[b as usize]);
            (length, (a, b))
        })
        .filter(|(length, _)| *length > longest)
        .collect();
    long.sort_by(|one, other| other.0.total_cmp(&one.0).then(one.1.cmp(&other.1)));
    let mut touched = vec![false; triangles.len()];
    let mut sources = Vec::new();
    for (length, (a, b)) in long {
        let beside = &sides[&(a, b)];
        if beside.iter().any(|&at| touched[at as usize]) || positions.len() >= most {
            continue;
        }
        let (from, to) = (positions[a as usize], positions[b as usize]);
        let (bend_a, bend_b) = (normals[a as usize], normals[b as usize]);
        let along = to - from;
        let rounded = (bend_b * along.dot(bend_b) - bend_a * along.dot(bend_a)) * 0.125;
        let middle = positions.len() as u32;
        positions.push((from + to) * 0.5 + rounded.clamp_length_max(ROUNDEST * length));
        pinned.push(pinned[a as usize] && pinned[b as usize]);
        sources.push([a, b]);
        for &at in beside {
            let triangle = triangles[at as usize];
            touched[at as usize] = true;
            triangles[at as usize] =
                triangle.map(|corner| if corner == b { middle } else { corner });
            triangles.push(triangle.map(|corner| if corner == a { middle } else { corner }));
        }
    }
    sources
}
