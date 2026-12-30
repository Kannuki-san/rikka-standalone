use glam::{Mat4, Vec3};
use rikka_humanoid::Anatomy;
use rikka_model_core::{HumanBone, Instance};
use rikka_physics_tailor::{Anchor, ClothAsset, EdgeKind};
use rikka_spatial::{Culling, Ray, TriangleBvh};

const HEM: f32 = 0.1;
const MOST_COMMON: f32 = 0.95;
const FARTHEST: f32 = 3.0;
const FACE: f32 = 1.0e-3;
const DEEPEST: f32 = 0.08;
const AROUND: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];
const ENCLOSED: usize = 5;

fn is_enclosed(skin: &TriangleBvh, at: Vec3) -> bool {
    let inner = AROUND.iter().filter(|&&way| {
        Ray::new(at, way)
            .and_then(|ray| skin.ray_cast(&ray, FARTHEST, Culling::None))
            .is_some_and(|hit| hit.normal.dot(way) > 0.0)
    });
    inner.count() >= ENCLOSED
}

/// Where on the figure something is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The place on the garment as it is modelled.
    pub rest: Vec3,
    /// Where it is now.
    pub now: Vec3,
    /// The part of the body it is nearest to.
    pub near: Option<HumanBone>,
}

/// How a garment sits right now, in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub garment: String,
    /// How much longer than at rest its threads are: the length 95 of 100 stay below.
    pub stretch: f32,
    /// The longest thread, and where it is.
    pub most_stretched: Option<(f32, Place)>,
    /// How far its lowest tenth went up against the hips since it was put on.
    pub hem_rise: f32,
    /// How far it slid along the body on average.
    pub slid: f32,
    /// How deep it lies in the body at worst, and where.
    pub sunk: Option<(f32, Place)>,
    /// Its highest and its lowest place.
    pub ends: [Place; 2],
}

pub(crate) struct Worn {
    particles: Vec<(usize, Vec3, Anchor)>,
    edges: Vec<([usize; 2], f32)>,
    hem: Vec<usize>,
}

pub(crate) struct Fitter {
    garments: Vec<Worn>,
    unrest: Vec<Mat4>,
    regions: Vec<Option<HumanBone>>,
    hips: Option<(usize, f32)>,
}

pub(crate) struct Sight<'a> {
    pub(crate) asset: &'a ClothAsset,
    pub(crate) positions: &'a [Vec3],
    pub(crate) body: Vec<Vec3>,
    pub(crate) instance: &'a Instance,
}

struct Carried {
    lifted: f32,
    moves: Vec<Mat4>,
}

impl Fitter {
    pub(crate) fn new(asset: &ClothAsset, anatomy: &Anatomy) -> Fitter {
        let mut garments: Vec<Worn> = asset
            .garments
            .iter()
            .map(|_| Worn {
                particles: Vec::new(),
                edges: Vec::new(),
                hem: Vec::new(),
            })
            .collect();
        let mut first = 0;
        for piece in &asset.pieces {
            for (at, particle) in piece.particles.iter().enumerate() {
                if let Some(garment) = particle.garment {
                    let held = (first + at, particle.rest, particle.anchor);
                    garments[garment as usize].particles.push(held);
                }
            }
            for edge in &piece.edges {
                let [one, other] = edge.ends.map(|end| piece.particles[end as usize].garment);
                if edge.kind == EdgeKind::Structural
                    && one == other
                    && let Some(garment) = one
                {
                    let ends = edge.ends.map(|end| first + end as usize);
                    garments[garment as usize].edges.push((ends, edge.rest));
                }
            }
            first += piece.particles.len();
        }
        for worn in &mut garments {
            let mut lowest: Vec<(f32, usize)> = worn
                .particles
                .iter()
                .enumerate()
                .map(|(at, (_, rest, _))| (rest.y, at))
                .collect();
            lowest.sort_by(|one, other| one.0.total_cmp(&other.0));
            let count = (lowest.len() as f32 * HEM).ceil() as usize;
            worn.hem = lowest[..count].iter().map(|(_, at)| *at).collect();
        }
        let hips = anatomy.node(HumanBone::Hips).map(|hips| {
            let hips = hips.index();
            (hips, asset.rest_worlds[hips].w_axis.y)
        });
        Fitter {
            garments,
            unrest: asset.rest_worlds.iter().map(Mat4::inverse).collect(),
            regions: asset
                .body
                .vertices
                .iter()
                .map(|vertex| anatomy.region(vertex.strongest()))
                .collect(),
            hips,
        }
    }

    pub(crate) fn fits(&self, sight: &Sight<'_>) -> Vec<Fit> {
        let triangles = sight.asset.body.triangles.clone();
        let skin = TriangleBvh::new(sight.body.clone(), triangles).ok();
        let place = sight.instance.transform();
        let worlds = sight.instance.worlds();
        let height = |hips: usize| (place * worlds[hips]).w_axis.y;
        let carried = Carried {
            lifted: self.hips.map_or(0.0, |(hips, rest)| height(hips) - rest),
            moves: worlds
                .iter()
                .zip(&self.unrest)
                .map(|(world, back)| place * *world * *back)
                .collect(),
        };
        self.garments
            .iter()
            .zip(&sight.asset.garments)
            .filter(|(worn, _)| !worn.particles.is_empty())
            .map(|(worn, name)| self.fit(worn, name, sight, skin.as_ref(), &carried))
            .collect()
    }

    fn fit(
        &self,
        worn: &Worn,
        name: &str,
        sight: &Sight<'_>,
        skin: Option<&TriangleBvh>,
        carried: &Carried,
    ) -> Fit {
        let near = |now: Vec3| {
            let nearest = skin?.closest_point(now, FARTHEST)?;
            let corner = sight.asset.body.triangles[nearest.triangle as usize][0];
            self.regions[corner as usize]
        };
        let place = |rest: Vec3, now: Vec3| Place {
            rest,
            now,
            near: near(now),
        };
        let rest_of = |at: usize| {
            let found = worn.particles.binary_search_by_key(&at, |(at, ..)| *at);
            found.map_or(Vec3::ZERO, |found| worn.particles[found].1)
        };
        let mut lengths: Vec<(f32, [usize; 2])> = worn
            .edges
            .iter()
            .map(|(ends, rest)| {
                let [one, other] = ends.map(|end| sight.positions[end]);
                (one.distance(other) / rest, *ends)
            })
            .collect();
        lengths.sort_by(|one, other| one.0.total_cmp(&other.0));
        let common = (lengths.len().saturating_sub(1) as f32 * MOST_COMMON) as usize;
        let mut sunk: Option<(f32, Vec3, Vec3)> = None;
        for &(at, rest, _) in &worn.particles {
            let now = sight.positions[at];
            let Some(nearest) = skin.and_then(|skin| skin.closest_point(now, DEEPEST)) else {
                continue;
            };
            let [a, b, c] = sight.asset.body.triangles[nearest.triangle as usize]
                .map(|corner| sight.body[corner as usize]);
            let normal = (b - a).cross(c - a);
            let is_behind =
                (now - nearest.point).dot(normal) < 0.0 && nearest.barycentric.min_element() > FACE;
            if is_behind
                && sunk.is_none_or(|(deepest, ..)| nearest.distance > deepest)
                && skin.is_some_and(|skin| is_enclosed(skin, now))
            {
                sunk = Some((nearest.distance, rest, now));
            }
        }
        let count = worn.particles.len() as f32;
        let slid: f32 = worn
            .particles
            .iter()
            .map(|(at, rest, anchor)| {
                let place = match anchor {
                    Anchor::Skinned { joints, weights } => {
                        let pulls = joints.iter().zip(weights);
                        let moved = pulls.fold(Mat4::ZERO, |sum, (joint, weight)| {
                            sum + carried.moves[joint.index()] * *weight
                        });
                        moved.transform_point3(*rest)
                    }
                    Anchor::Surface { .. } => sight.positions[*at],
                };
                sight.positions[*at].distance(place)
            })
            .sum();
        let hem: f32 = worn
            .hem
            .iter()
            .map(|&at| {
                let (at, rest, _) = worn.particles[at];
                sight.positions[at].y - rest.y
            })
            .sum();
        let end = |sign: f32| {
            let height = |(at, ..): &(usize, Vec3, Anchor)| sight.positions[*at].y * sign;
            let end = worn
                .particles
                .iter()
                .max_by(|one, other| height(one).total_cmp(&height(other)));
            end.map_or_else(
                || place(Vec3::ZERO, Vec3::ZERO),
                |(at, rest, _)| place(*rest, sight.positions[*at]),
            )
        };
        Fit {
            garment: name.to_owned(),
            stretch: lengths.get(common).map_or(1.0, |(length, _)| *length),
            most_stretched: lengths.last().map(|(length, [one, other])| {
                let rest = (rest_of(*one) + rest_of(*other)) * 0.5;
                let now = (sight.positions[*one] + sight.positions[*other]) * 0.5;
                (*length, place(rest, now))
            }),
            hem_rise: hem / worn.hem.len().max(1) as f32 - carried.lifted,
            slid: slid / count,
            sunk: sunk.map(|(depth, rest, now)| (depth, place(rest, now))),
            ends: [end(1.0), end(-1.0)],
        }
    }
}
