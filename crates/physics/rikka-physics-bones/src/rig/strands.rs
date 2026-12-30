use std::collections::{BTreeSet, HashMap};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{Mat4, Quat, Vec3};
use rikka_model_core::{
    ColliderShape, Model, NodeId, Strand, Swing, SwingCollider, SwingLimit, SwingRange, Swings,
    along_strand, lie_along,
};
use rikka_spatial::{closest_point_on_segment, closest_points_segments};

use super::rigid_part;

const SHORTEST: f32 = 1.0e-3;
const THINNEST: f32 = 1.0e-3;
const LEAST_THICKNESS: f32 = 0.5;
const LIGHTEST: f32 = 1.0e-4;
const LEAST_BESIDE_NEXT: f32 = 0.25;
const WIDEST_CONE: f32 = PI - 0.01;
const LAST_CLASS: usize = 61;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Holder {
    Part(usize),
    Anchor(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StrandShape {
    Capsule {
        end: Vec3,
        radius: f32,
    },
    Panel {
        center: Vec3,
        turn: Quat,
        half_extents: Vec3,
    },
}

/// A ball at the end of a bone that meets what the bone itself starts within.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tip {
    pub radius: f32,
    pub mask: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Reach {
    Free,
    Cone(f32),
    Hinge(f32),
    Spherical { pitch: f32, yaw: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrandPart {
    pub node: NodeId,
    pub holder: Holder,
    pub anchor: usize,
    pub rest: (Vec3, Quat),
    pub end: Vec3,
    pub shape: StrandShape,
    pub tip: Option<Tip>,
    pub mass: f32,
    pub hanging_mass: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub hertz: f32,
    pub gravity: f32,
    pub support: f32,
    pub carried: f32,
    pub air: f32,
    pub wind: f32,
    pub stretch: f32,
    pub squish: f32,
    pub reach: Reach,
    pub limit_turn: Quat,
    pub bone_turn: Quat,
    pub mask: u64,
    pub group: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrandLink {
    pub parts: (usize, usize),
    pub length: f32,
    pub hertz: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StrandCollider {
    pub node: NodeId,
    pub shape: ColliderShape,
    pub inside: bool,
    pub category: u64,
}

/// A bone that holds strands and does not swing itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Anchor {
    pub node: Option<NodeId>,
    pub rest: (Vec3, Quat),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct StrandRig {
    pub parts: Vec<StrandPart>,
    pub anchors: Vec<Anchor>,
    pub links: Vec<StrandLink>,
    pub colliders: Vec<StrandCollider>,
    pub strands: usize,
}

impl StrandRig {
    pub(crate) const SWINGS: u64 = 1 << 62;
    pub(crate) const FLOOR: u64 = 1 << 63;
}

#[derive(Clone, Copy)]
struct Place {
    swing: usize,
    strand: usize,
    level: usize,
}

struct Ends {
    head: Vec3,
    tip: Vec3,
}

pub(super) fn rig(model: &Model, swings: &Swings, rest: &[Mat4]) -> StrandRig {
    let mut places: HashMap<NodeId, Place> = HashMap::new();
    for (swing, held) in swings.swings.iter().enumerate() {
        for (strand, held) in held.strands.iter().enumerate() {
            for (level, node) in held.swinging().iter().enumerate() {
                places.entry(*node).or_insert(Place {
                    swing,
                    strand,
                    level,
                });
            }
        }
    }
    let classes = classes(swings);
    let mut rig = StrandRig {
        strands: swings.swings.iter().map(|swing| swing.strands.len()).sum(),
        ..StrandRig::default()
    };
    let mut part_of: HashMap<NodeId, usize> = HashMap::new();
    let mut anchor_of: HashMap<Option<NodeId>, usize> = HashMap::new();
    for node in model.order() {
        let Some(place) = places.get(&node) else {
            continue;
        };
        let swing = &swings.swings[place.swing];
        let strand = &swing.strands[place.strand];
        let ends = ends(strand, place.level, rest);
        let length = ends.head.distance(ends.tip);
        if length < SHORTEST {
            continue;
        }
        let above =
            std::iter::successors(model.node(node).parent, |above| model.node(*above).parent)
                .find_map(|above| part_of.get(&above).copied());
        let holder = match above {
            Some(part) => Holder::Part(part),
            None => {
                let parent = model.node(node).parent;
                Holder::Anchor(*anchor_of.entry(parent).or_insert_with(|| {
                    rig.anchors.push(Anchor {
                        node: parent,
                        rest: rigid_part(
                            parent.map_or(Mat4::IDENTITY, |parent| world(rest, parent)),
                        ),
                    });
                    rig.anchors.len() - 1
                }))
            }
        };
        let anchor = match holder {
            Holder::Part(part) => rig.parts[part].anchor,
            Holder::Anchor(anchor) => anchor,
        };
        let count = strand.swinging().len();
        let along = along_strand(place.level, count);
        let (head, turn) = rigid_part(world(rest, node));
        let end = turn.inverse() * (ends.tip - head);
        let axis = end / length;
        let feel = &swing.feel;
        let radius = swing.radius.at(along).max(THINNEST);
        let bone_turn = bone_turn(axis);
        let mut meets = Meets::new(radius, ends.head.y.min(ends.tip.y));
        for index in &swing.colliders {
            if let (Some(collider), Some(class)) =
                (swings.colliders.get(*index), classes.get(index))
            {
                meets.add(room(collider, rest, &ends), *class);
            }
        }
        part_of.insert(node, rig.parts.len());
        rig.parts.push(StrandPart {
            node,
            holder,
            anchor,
            rest: (head, turn),
            end,
            shape: shape(swing, *place, rest, turn, end, meets.radius),
            tip: meets.tip,
            mass: (feel.mass.at(along) * length).max(LIGHTEST),
            hanging_mass: 0.0,
            stiffness: 0.0,
            damping: feel.damping.at(along).max(0.0),
            hertz: feel.hertz.at(along).max(0.0),
            gravity: feel.gravity.at(along),
            support: feel.support.at(along).clamp(0.0, 1.0),
            carried: feel.carried.at(along).clamp(0.0, 1.0),
            air: feel.air.at(along).max(0.0),
            wind: feel.wind.at(along),
            stretch: feel.stretch.at(along).max(0.0) * length,
            squish: feel.squish.at(along).clamp(0.0, 1.0) * length,
            reach: reach(swing.limit.as_ref(), along),
            limit_turn: match &swing.limit {
                Some(limit) => lie_along(axis) * limit.rotation * Quat::from_rotation_x(-FRAC_PI_2),
                None => bone_turn,
            },
            bone_turn,
            mask: match swing.meets_swings {
                true => meets.mask | StrandRig::SWINGS,
                false => meets.mask,
            },
            group: -(place.swing as i32 + 1),
        });
    }
    balance(&mut rig.parts);
    stiffen(&mut rig.parts);
    rig.links = links(swings, &rig.parts, &part_of);
    rig.colliders = swings
        .colliders
        .iter()
        .enumerate()
        .filter_map(|(index, collider)| {
            Some(StrandCollider {
                node: collider.node,
                shape: collider.shape,
                inside: collider.inside,
                category: *classes.get(&index)?,
            })
        })
        .collect();
    rig
}

fn classes(swings: &Swings) -> HashMap<usize, u64> {
    let used: BTreeSet<usize> = swings
        .swings
        .iter()
        .flat_map(|swing| swing.colliders.iter().copied())
        .filter(|collider| *collider < swings.colliders.len())
        .collect();
    used.into_iter()
        .enumerate()
        .map(|(class, collider)| (collider, 1 << class.min(LAST_CLASS)))
        .collect()
}

/// The room between a collider and a bone at rest, below 0 where the bone reaches into it.
#[derive(Clone, Copy)]
struct Room {
    bone: f32,
    tip: f32,
}

fn room(collider: &SwingCollider, rest: &[Mat4], ends: &Ends) -> Room {
    let placed = world(rest, collider.node);
    let (start, end, radius) = match collider.shape {
        ColliderShape::Plane { center, normal } => {
            let center = placed.transform_point3(center);
            let normal = placed.transform_vector3(normal).normalize_or(Vec3::Y);
            let above = |at: Vec3| (at - center).dot(normal);
            return Room {
                bone: above(ends.head).min(above(ends.tip)),
                tip: above(ends.tip),
            };
        }
        ColliderShape::Sphere { center, radius } => (center, center, radius),
        ColliderShape::Capsule { start, end, radius } => (start, end, radius),
    };
    let (start, end) = (placed.transform_point3(start), placed.transform_point3(end));
    let away = |at: Vec3| closest_point_on_segment(at, start, end).point.distance(at);
    match collider.inside {
        true => Room {
            bone: radius - away(ends.head).max(away(ends.tip)),
            tip: radius - away(ends.tip),
        },
        false => Room {
            bone: closest_points_segments([start, end], [ends.head, ends.tip])
                .distance_squared
                .sqrt()
                - radius,
            tip: away(ends.tip) - radius,
        },
    }
}

/// What a bone bounces off and how thick it may be without touching any of it at rest, which
/// would keep pushing it out of its modelled place.
struct Meets {
    wanted: f32,
    radius: f32,
    mask: u64,
    tip: Option<Tip>,
}

impl Meets {
    fn new(wanted: f32, height: f32) -> Meets {
        Meets {
            wanted,
            radius: wanted,
            mask: match height > wanted {
                true => StrandRig::FLOOR,
                false => 0,
            },
            tip: None,
        }
    }

    /// The whole bone meets a collider it is clear of. Where only its tip is, the tip does.
    fn add(&mut self, room: Room, class: u64) {
        if room.bone >= self.wanted * LEAST_THICKNESS {
            self.radius = self.radius.min(room.bone);
            self.mask |= class;
        } else if room.tip >= THINNEST {
            let tip = self.tip.get_or_insert(Tip {
                radius: self.wanted,
                mask: 0,
            });
            tip.radius = tip.radius.min(room.tip);
            tip.mask |= class;
        }
    }
}

fn world(rest: &[Mat4], node: NodeId) -> Mat4 {
    rest.get(node.index()).copied().unwrap_or(Mat4::IDENTITY)
}

fn ends(strand: &Strand, level: usize, rest: &[Mat4]) -> Ends {
    let head = world(rest, strand.nodes[level]);
    let tip = match strand.nodes.get(level + 1) {
        Some(next) => world(rest, *next).w_axis.truncate(),
        None => head.transform_point3(strand.tail.unwrap_or_default()),
    };
    Ends {
        head: head.w_axis.truncate(),
        tip,
    }
}

fn bone_turn(axis: Vec3) -> Quat {
    lie_along(axis) * Quat::from_rotation_x(-FRAC_PI_2)
}

fn reach(limit: Option<&SwingLimit>, along: f32) -> Reach {
    let Some(limit) = limit else {
        return Reach::Free;
    };
    match &limit.range {
        SwingRange::Cone { angle } if angle.at(along) >= WIDEST_CONE => Reach::Free,
        SwingRange::Cone { angle } => Reach::Cone(angle.at(along).max(0.0)),
        SwingRange::Hinge { angle } => Reach::Hinge(angle.at(along).clamp(0.0, WIDEST_CONE)),
        SwingRange::Spherical { pitch, yaw } => Reach::Spherical {
            pitch: pitch.at(along).clamp(0.0, WIDEST_CONE),
            yaw: yaw.at(along).clamp(0.0, FRAC_PI_2),
        },
    }
}

fn shape(
    swing: &Swing,
    place: Place,
    rest: &[Mat4],
    turn: Quat,
    end: Vec3,
    radius: f32,
) -> StrandShape {
    let middle = |strand: usize| {
        let strand = &swing.strands[strand];
        let last = strand.swinging().len().checked_sub(1)?;
        let ends = ends(strand, place.level.min(last), rest);
        Some((ends.head + ends.tip) * 0.5)
    };
    let axis = end.normalize_or(Vec3::Y);
    let count = swing.strands.len();
    let panel = swing.weave.panel(place.strand, count, turn * axis, middle);
    match panel {
        Some(panel) if panel.width > 2.0 * radius => StrandShape::Panel {
            center: end * 0.5,
            turn: turn.inverse() * panel.turn,
            half_extents: Vec3::new(panel.width * 0.5, end.length() * 0.5, radius),
        },
        _ => StrandShape::Capsule { end, radius },
    }
}

fn balance(parts: &mut [StrandPart]) {
    for index in (0..parts.len()).rev() {
        if let Holder::Part(holder) = parts[index].holder {
            let least = parts[index].mass * LEAST_BESIDE_NEXT;
            parts[holder].mass = parts[holder].mass.max(least);
        }
    }
}

fn stiffen(parts: &mut [StrandPart]) {
    let mut inertia = vec![0.0f32; parts.len()];
    let mut hanging = vec![0.0f32; parts.len()];
    for index in 0..parts.len() {
        let part = parts[index];
        let middle = part.rest.0 + part.rest.1 * (part.end * 0.5);
        let own = part.end.length_squared() / 12.0;
        let mut above = Some(index);
        while let Some(at) = above {
            inertia[at] += part.mass * (middle.distance_squared(parts[at].rest.0) + own);
            hanging[at] += part.mass;
            above = match parts[at].holder {
                Holder::Part(holder) => Some(holder),
                Holder::Anchor(_) => None,
            };
        }
    }
    for ((part, inertia), hanging) in parts.iter_mut().zip(inertia).zip(hanging) {
        let rate = TAU * part.hertz;
        part.hanging_mass = hanging;
        part.stiffness = inertia * rate * rate;
        part.damping *= 2.0 * inertia * rate;
    }
}

fn links(
    swings: &Swings,
    parts: &[StrandPart],
    part_of: &HashMap<NodeId, usize>,
) -> Vec<StrandLink> {
    let mut links = Vec::new();
    for swing in &swings.swings {
        for (index, strand) in swing.strands.iter().enumerate() {
            let [_, Some(next)] = swing.weave.beside(index, swing.strands.len()) else {
                continue;
            };
            let pairs = strand.swinging().iter().zip(swing.strands[next].swinging());
            for (one, other) in pairs {
                let (Some(&one), Some(&other)) = (part_of.get(one), part_of.get(other)) else {
                    continue;
                };
                let tip = |part: &StrandPart| part.rest.0 + part.rest.1 * part.end;
                links.push(StrandLink {
                    parts: (one, other),
                    length: tip(&parts[one]).distance(tip(&parts[other])),
                    hertz: parts[one].hertz.max(parts[other].hertz),
                });
            }
        }
    }
    links
}
