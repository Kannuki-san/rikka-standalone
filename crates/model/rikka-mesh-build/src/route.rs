use std::cmp::Ordering;
use std::collections::BinaryHeap;

use rikka_polymesh::{GroupedIndices, Polymesh};

#[derive(Clone, Copy, PartialEq)]
struct Visit {
    cost: f32,
    point: u32,
}

impl Eq for Visit {}

impl Ord for Visit {
    fn cmp(&self, other: &Visit) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then(other.point.cmp(&self.point))
    }
}

impl PartialOrd for Visit {
    fn partial_cmp(&self, other: &Visit) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The cheapest edges from one of the points `from` to a point that `is_end`, the last edge
/// first, or none where no way leads. `around` is [`Polymesh::point_edges`], and `cost` tells what
/// an edge costs unless it is closed.
pub fn cheapest_route(
    mesh: &Polymesh,
    around: &GroupedIndices,
    from: &[u32],
    is_end: impl Fn(u32) -> bool,
    cost: impl Fn(usize) -> Option<f32>,
) -> Option<Vec<u32>> {
    let mut costs = vec![f32::INFINITY; mesh.point_count()];
    let mut back: Vec<Option<(u32, u32)>> = vec![None; mesh.point_count()];
    let mut waiting = BinaryHeap::new();
    for &point in from {
        costs[point as usize] = 0.0;
        waiting.push(Visit { cost: 0.0, point });
    }
    while let Some(Visit {
        cost: travelled,
        point,
    }) = waiting.pop()
    {
        if travelled > costs[point as usize] {
            continue;
        }
        if is_end(point) {
            let mut edges = Vec::new();
            let mut at = point;
            while let Some((edge, before)) = back[at as usize] {
                edges.push(edge);
                at = before;
            }
            return Some(edges);
        }
        for &edge in around.get(point as usize) {
            let Some(own) = cost(edge as usize) else {
                continue;
            };
            let [a, b] = mesh.edges[edge as usize];
            let next = if a == point { b } else { a };
            let through = travelled + own;
            if through < costs[next as usize] {
                costs[next as usize] = through;
                back[next as usize] = Some((edge, point));
                waiting.push(Visit {
                    cost: through,
                    point: next,
                });
            }
        }
    }
    None
}
