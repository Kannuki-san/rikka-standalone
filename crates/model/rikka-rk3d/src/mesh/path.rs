use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Mesh, Path};
use crate::array::Array;
use crate::key::Key;

const LONGEST_DETOUR: f32 = 1.5;
const MICROMETRES: f32 = 1e6;

type Neighbours = FxHashMap<u32, Vec<u32>>;

impl Path {
    pub(super) fn through(name: &str, points: Vec<u32>) -> Option<Path> {
        (points.len() >= 2).then(|| Path {
            name: name.to_owned(),
            points: Array::from(points),
        })
    }
}

impl Mesh {
    /// Lines after an edit of the mesh: without the points that are gone, and along the new edges
    /// where the old ones were split. A line of which less than two points are left is gone.
    #[must_use]
    pub fn retraced(&self, paths: &BTreeMap<Key, Path>) -> BTreeMap<Key, Path> {
        if paths.is_empty() {
            return BTreeMap::new();
        }
        let ground = Ground {
            mesh: self,
            sides: self.face_edges(),
            neighbours: OnceCell::new(),
        };
        paths
            .iter()
            .filter_map(|(key, path)| Some((key.clone(), ground.retraced(path)?)))
            .collect()
    }
}

struct Ground<'m> {
    mesh: &'m Mesh,
    sides: FxHashSet<[u32; 2]>,
    neighbours: OnceCell<Neighbours>,
}

impl Ground<'_> {
    fn neighbours(&self) -> &Neighbours {
        self.neighbours.get_or_init(|| {
            let mut neighbours = Neighbours::default();
            for &[a, b] in &self.sides {
                neighbours.entry(a).or_default().push(b);
                neighbours.entry(b).or_default().push(a);
            }
            neighbours
        })
    }

    fn retraced(&self, path: &Path) -> Option<Path> {
        let kept: Vec<u32> = path
            .points
            .iter()
            .copied()
            .filter(|&id| self.mesh.point_index(id).is_some())
            .collect();
        let is_joined = |a: u32, b: u32| self.sides.contains(&[a.min(b), a.max(b)]);
        if kept.windows(2).all(|pair| is_joined(pair[0], pair[1])) {
            return Path::through(&path.name, kept);
        }
        let mut taken: FxHashSet<u32> = kept.iter().copied().collect();
        let mut points = Vec::with_capacity(kept.len());
        for (at, &id) in kept.iter().enumerate() {
            points.push(id);
            if let Some(&next) = kept.get(at + 1)
                && !is_joined(id, next)
            {
                let between = self.route(id, next, &taken);
                taken.extend(&between);
                points.extend(between);
            }
        }
        Path::through(&path.name, points)
    }

    fn apart(&self, a: u32, b: u32) -> f32 {
        let mesh = self.mesh;
        let place = |id| mesh.point_index(id).map(|index| mesh.positions[index]);
        place(a)
            .zip(place(b))
            .map_or(f32::INFINITY, |(a, b)| a.distance(b))
    }

    fn route(&self, from: u32, to: u32, taken: &FxHashSet<u32>) -> Vec<u32> {
        let steps = |distance: f32| (distance * MICROMETRES).ceil() as u64;
        let farthest = steps(self.apart(from, to) * LONGEST_DETOUR);
        let mut reached: FxHashMap<u32, (u64, u32)> = FxHashMap::from_iter([(from, (0, from))]);
        let mut queue = BinaryHeap::from([Reverse((0, from))]);
        while let Some(Reverse((travelled, id))) = queue.pop() {
            if id == to {
                break;
            }
            if reached[&id].0 < travelled {
                continue;
            }
            for &next in self.neighbours().get(&id).into_iter().flatten() {
                let distance = travelled + steps(self.apart(id, next)).max(1);
                let is_free = next == to || !taken.contains(&next);
                let is_nearer = reached
                    .get(&next)
                    .is_none_or(|(known, _)| distance < *known);
                if is_free && is_nearer && distance <= farthest {
                    reached.insert(next, (distance, id));
                    queue.push(Reverse((distance, next)));
                }
            }
        }
        let mut route = Vec::new();
        let mut at = to;
        while let Some(&(_, before)) = reached.get(&at)
            && before != from
            && at != from
        {
            route.push(before);
            at = before;
        }
        route.reverse();
        route
    }
}
