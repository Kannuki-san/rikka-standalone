use rikka_mesh_build::cheapest_route;
use rikka_polymesh::Polymesh;

use crate::support::grid;

fn passed(mesh: &Polymesh, closed: &[[u32; 2]], dear: [u32; 2]) -> Option<Vec<[u32; 2]>> {
    let ends = |edge: usize| {
        let mut ends = mesh.edges[edge];
        ends.sort_unstable();
        ends
    };
    let cost = |edge: usize| match ends(edge) {
        ends if closed.contains(&ends) => None,
        ends if ends == dear => Some(10.0),
        _ => Some(1.0),
    };
    let route = cheapest_route(mesh, &mesh.point_edges(), &[0], |point| point == 2, cost)?;
    Some(route.into_iter().map(|edge| ends(edge as usize)).collect())
}

#[test]
fn a_route_avoids_dear_edges_and_never_takes_closed_ones() {
    let mesh = grid(2, 1);
    let nothing = [9, 9];
    assert_eq!(passed(&mesh, &[], nothing), Some(vec![[1, 2], [0, 1]]));
    let around = Some(vec![[2, 5], [4, 5], [1, 4], [0, 1]]);
    assert_eq!(passed(&mesh, &[[0, 3]], [1, 2]), around);
    assert_eq!(passed(&mesh, &[[0, 3], [1, 2]], nothing), around);
    assert_eq!(passed(&mesh, &[[1, 2], [2, 5]], nothing), None);
}
