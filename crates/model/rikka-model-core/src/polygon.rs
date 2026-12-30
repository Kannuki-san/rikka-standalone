use glam::{Vec2, Vec3};

#[must_use]
pub fn normal(points: impl Iterator<Item = Vec3> + Clone) -> Option<Vec3> {
    let mut previous = points.clone().last()?;
    let mut normal = Vec3::ZERO;
    for current in points {
        normal.x += (previous.y - current.y) * (previous.z + current.z);
        normal.y += (previous.z - current.z) * (previous.x + current.x);
        normal.z += (previous.x - current.x) * (previous.y + current.y);
        previous = current;
    }
    match normal.length() {
        length if length > 0.0 && length.is_finite() => Some(normal / length),
        _ => None,
    }
}

#[must_use]
pub fn project(points: impl Iterator<Item = Vec3>, normal: Vec3) -> Vec<Vec2> {
    let (first, second) = basis(-normal);
    points
        .map(|point| Vec2::new(first.dot(point), second.dot(point)))
        .collect()
}

#[derive(Debug, Default)]
pub struct Triangulator {
    coords: Vec<Vec2>,
    clipper: Clipper,
    triangles: Vec<[u32; 3]>,
}

impl Triangulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn triangulate(&mut self, points: &[Vec3]) -> &[[u32; 3]] {
        match points.len() {
            0..=2 => {
                self.triangles.clear();
                &self.triangles
            }
            3 => {
                self.triangles.clear();
                self.triangles.push([0, 1, 2]);
                &self.triangles
            }
            _ => {
                let facing = normal(points.iter().copied()).unwrap_or(Vec3::Z);
                self.triangulate_along(points.iter().copied(), facing)
            }
        }
    }

    pub fn triangulate_along(
        &mut self,
        points: impl Iterator<Item = Vec3>,
        normal: Vec3,
    ) -> &[[u32; 3]] {
        let (first, second) = basis(-normal);
        self.coords.clear();
        self.coords
            .extend(points.map(|point| Vec2::new(first.dot(point), second.dot(point))));
        self.clipper.clip(&self.coords, &mut self.triangles);
        &self.triangles
    }

    pub fn triangulate_flat(&mut self, coords: &[Vec2]) -> &[[u32; 3]] {
        self.clipper.clip(coords, &mut self.triangles);
        &self.triangles
    }
}

#[must_use]
pub fn basis(normal: Vec3) -> (Vec3, Vec3) {
    let squared = normal.x * normal.x + normal.y * normal.y;
    if squared > f32::EPSILON {
        let scale = 1.0 / squared.sqrt();
        let first = Vec3::new(normal.y * scale, -normal.x * scale, 0.0);
        let second = Vec3::new(
            -normal.z * first.y,
            normal.z * first.x,
            normal.x * first.y - normal.y * first.x,
        );
        (first, second)
    } else {
        let sign = if normal.z < 0.0 { -1.0 } else { 1.0 };
        (Vec3::new(sign, 0.0, 0.0), Vec3::Y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sign {
    Concave,
    Tangential,
    Convex,
}

fn sign(a: Vec2, b: Vec2, c: Vec2) -> Sign {
    let along_b = b - c;
    let along_a = a - c;
    let area = along_b.x * along_a.y - along_a.x * along_b.y;
    if area > 0.0 {
        Sign::Convex
    } else if area == 0.0 {
        Sign::Tangential
    } else {
        Sign::Concave
    }
}

#[derive(Debug, Default)]
struct Ring {
    next: Vec<usize>,
    previous: Vec<usize>,
    points: Vec<Vec2>,
    index: Vec<u32>,
    signs: Vec<Sign>,
}

impl Ring {
    fn fill(&mut self, coords: &[Vec2]) {
        let count = coords.len();
        let mut cross = 0.0;
        let mut previous = coords[count - 1];
        for &current in coords {
            cross += (previous.x - current.x) * (current.y + previous.y);
            previous = current;
        }
        let forward = cross <= 0.0;
        self.next.clear();
        self.next.extend((0..count).map(|slot| (slot + 1) % count));
        self.previous.clear();
        self.previous
            .extend((0..count).map(|slot| (slot + count - 1) % count));
        self.index.clear();
        self.index.extend((0..count).map(|slot| match forward {
            true => slot as u32,
            false => (count - 1 - slot) as u32,
        }));
        self.points.clear();
        self.points
            .extend(self.index.iter().map(|&index| coords[index as usize]));
        self.signs.clear();
        self.signs
            .extend((0..count).map(|slot| sign_at(&self.next, &self.previous, &self.points, slot)));
    }

    fn step(&self, slot: usize, reverse: bool) -> usize {
        match reverse {
            true => self.previous[slot],
            false => self.next[slot],
        }
    }
}

fn sign_at(next: &[usize], previous: &[usize], points: &[Vec2], slot: usize) -> Sign {
    sign(points[previous[slot]], points[slot], points[next[slot]])
}

const CORNERS_PER_CELL: usize = 2;
const STEPS_PER_CORNER: usize = 256;

#[derive(Debug, Default)]
struct Grid {
    side: usize,
    low: Vec2,
    cells_per_unit: Vec2,
    starts: Vec<u32>,
    slots: Vec<u32>,
}

impl Grid {
    fn fill(&mut self, ring: &Ring, concave: usize) {
        self.side = (concave / CORNERS_PER_CELL).isqrt().max(1);
        let (low, high) = ring.points.iter().fold(
            (Vec2::INFINITY, Vec2::NEG_INFINITY),
            |(low, high), &point| (point.min(low), point.max(high)),
        );
        self.low = low;
        self.cells_per_unit = Vec2::splat(self.side as f32) / (high - low);
        self.starts.clear();
        self.starts.resize(self.side * self.side + 1, 0);
        let is_listed = |slot: &usize| ring.signs[*slot] != Sign::Convex;
        for slot in (0..ring.points.len()).filter(is_listed) {
            let [column, row] = self.cell(ring.points[slot]);
            self.starts[row * self.side + column] += 1;
        }
        let mut end = 0;
        for start in &mut self.starts {
            end += *start;
            *start = end;
        }
        self.slots.clear();
        self.slots.resize(concave, 0);
        for slot in (0..ring.points.len()).filter(is_listed) {
            let [column, row] = self.cell(ring.points[slot]);
            let start = &mut self.starts[row * self.side + column];
            *start -= 1;
            self.slots[*start as usize] = slot as u32;
        }
    }

    fn cell(&self, point: Vec2) -> [usize; 2] {
        let place = (point - self.low) * self.cells_per_unit;
        [place.x, place.y].map(|place| (place as usize).min(self.side - 1))
    }

    fn listed(&self, column: usize, row: usize) -> &[u32] {
        let cell = row * self.side + column;
        &self.slots[self.starts[cell] as usize..self.starts[cell + 1] as usize]
    }
}

#[derive(Debug, Default)]
struct Clipper {
    ring: Ring,
    grid: Grid,
    concave: usize,
    steps: usize,
}

impl Clipper {
    fn clip(&mut self, coords: &[Vec2], triangles: &mut Vec<[u32; 3]>) {
        triangles.clear();
        let count = coords.len();
        if count < 3 {
            return;
        }
        self.ring.fill(coords);
        let signs = self.ring.signs.iter();
        self.concave = signs.filter(|sign| **sign != Sign::Convex).count();
        self.grid.fill(&self.ring, self.concave);
        self.steps = count.saturating_mul(STEPS_PER_CORNER);

        triangles.reserve(count - 2);
        let mut head = 0;
        let mut ear_start = head;
        let mut reverse = false;
        for remaining in (4..=count).rev() {
            let ear = self.find_ear(ear_start, reverse, remaining);
            let ring = &mut self.ring;
            if ring.signs[ear] != Sign::Convex {
                self.concave -= 1;
                ring.signs[ear] = Sign::Convex;
            }
            let previous = ring.previous[ear];
            let next = ring.next[ear];
            triangles.push([ring.index[previous], ring.index[ear], ring.index[next]]);
            ring.next[previous] = next;
            ring.previous[next] = previous;
            if head == ear {
                head = next;
            }

            for neighbour in [previous, next] {
                if ring.signs[neighbour] != Sign::Convex {
                    ring.signs[neighbour] =
                        sign_at(&ring.next, &ring.previous, &ring.points, neighbour);
                    if ring.signs[neighbour] == Sign::Convex {
                        self.concave -= 1;
                    }
                }
            }
            ear_start = match reverse {
                true => ring.previous[previous],
                false => ring.next[next],
            };
            if ring.signs[ear_start] != Sign::Convex {
                ear_start = ring.step(ear_start, reverse);
                reverse = !reverse;
            }
        }
        let ring = &self.ring;
        let second = ring.next[head];
        let third = ring.next[second];
        triangles.push([ring.index[head], ring.index[second], ring.index[third]]);
    }

    fn find_ear(&mut self, start: usize, reverse: bool, remaining: usize) -> usize {
        for accept in [Sign::Convex, Sign::Tangential] {
            let mut ear = start;
            for _ in 0..remaining {
                if self.steps == 0 {
                    return start;
                }
                if self.is_ear(ear, accept) {
                    return ear;
                }
                ear = self.ring.step(ear, reverse);
            }
        }
        let mut ear = start;
        for _ in 0..remaining {
            if self.ring.signs[ear] != Sign::Concave {
                return ear;
            }
            ear = self.ring.next[ear];
        }
        ear
    }

    fn is_ear(&mut self, tip: usize, accept: Sign) -> bool {
        if self.concave == 0 {
            return true;
        }
        self.steps = self.steps.saturating_sub(1);
        let ring = &self.ring;
        if ring.signs[tip] != accept {
            return false;
        }
        let slots = [ring.previous[tip], tip, ring.next[tip]];
        let [first, second, third] = slots.map(|slot| ring.points[slot]);
        let low = self.grid.cell(first.min(second).min(third));
        let high = self.grid.cell(first.max(second).max(third));
        for row in low[1]..=high[1] {
            for column in low[0]..=high[0] {
                let listed = self.grid.listed(column, row);
                self.steps = self.steps.saturating_sub(1 + listed.len());
                let is_covered = listed.iter().any(|&slot| {
                    let slot = slot as usize;
                    let candidate = ring.points[slot];
                    ring.signs[slot] != Sign::Convex
                        && !slots.contains(&slot)
                        && sign(third, first, candidate) != Sign::Concave
                        && sign(first, second, candidate) != Sign::Concave
                        && sign(second, third, candidate) != Sign::Concave
                });
                if is_covered {
                    return false;
                }
            }
        }
        true
    }
}
