use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Quat, Vec3};
use rikka_mmd::{
    MMD_UNIT_SCALE, PmxJoint, PmxJointKind, PmxLimits, PmxPhysics, PmxRigidBody, PmxShape,
};
use rikka_model_core::{Panel, along_strand};
use rikka_rk3d::{ColliderShape, ElementRef, Scope, Swing, SwingRange};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Scene;
use super::pmx::{Bodies, Bones};
use super::swings::Traced;
use super::vrm::find_collider;

const SWINGING_GROUP: u8 = 3;
const BODY_GROUP: u8 = 4;
const THINNEST: f32 = 0.004;
const LIGHTEST: f32 = 0.01;
const ANCHOR: f32 = 0.01;
const WIDEST_TURN: f32 = 1.2;
const TWIST: f32 = 0.1;
const STIFFEST: f32 = 1.0e4;
const PLANE_REACH: f32 = 2.0;
const WEAVE_GIVES: f32 = 0.1;
const WEAVE_FOLDS: f32 = 0.7;

struct Made {
    body: usize,
    tip: Vec3,
    turn: Quat,
}

impl Scene<'_> {
    /// Rigid bodies and joints that swing as the strands do.
    pub(super) fn made_physics(
        &self,
        home: &Scope,
        swings: &[Swing],
        bones: &Bones,
        bodies: &mut Bodies,
        walls: &mut FxHashSet<ElementRef>,
    ) {
        let place = |index: usize| bones.index.get(self.rig.place(index)).copied();
        for swing in swings {
            for collider in &swing.colliders {
                let collider = collider.resolved(home);
                if walls.insert(collider.clone()) {
                    bodies.list.extend(self.wall(&collider, bones));
                }
            }
            let strands = self.trace(home, swing);
            let mut anchors: FxHashMap<usize, usize> = FxHashMap::default();
            let mut made: Vec<Vec<Made>> = Vec::new();
            for (index, strand) in strands.iter().enumerate() {
                let count = strand.lengths.len();
                let stiffness = self.stiffness(swing, strand);
                let mut held: Vec<Made> = Vec::with_capacity(count);
                for (level, (_, bone)) in strand.swinging().iter().enumerate() {
                    let share = along_strand(level, count);
                    let (start, end) = self.ends(strand, level);
                    let length = strand.lengths[level];
                    let radius = swing.radius.at(share).max(THINNEST);
                    let panel = self.panel(swing, &strands, index, level);
                    let (shape, size, turn) = match panel {
                        Some(panel) if panel.width > 2.0 * radius => (
                            PmxShape::Box,
                            Vec3::new(panel.width * 0.5, length * 0.5, radius),
                            panel.turn,
                        ),
                        _ => (
                            PmxShape::Capsule,
                            Vec3::new(radius, (length - 2.0 * radius).max(0.0), 0.0),
                            Quat::from_rotation_arc(Vec3::Y, (end - start).normalize_or(Vec3::Y)),
                        ),
                    };
                    let feel = &swing.feel;
                    let rate = TAU * feel.hertz.at(share);
                    let slows = feel.air.at(share);
                    let settles = slows + 2.0 * feel.damping.at(share) * rate;
                    let above = match held.last() {
                        Some(held) => Some(held.body),
                        None => self.rig.parent(*bone).map(|parent| {
                            *anchors.entry(parent).or_insert_with(|| {
                                bodies.list.push(PmxRigidBody {
                                    name: format!("{}+", self.rig.bone(parent).name),
                                    bone: place(parent),
                                    position: self.rig.position(parent),
                                    size: Vec3::splat(ANCHOR),
                                    collision_mask: 0,
                                    ..body(PmxPhysics::Static)
                                });
                                bodies.list.len() - 1
                            })
                        }),
                    };
                    let name = self.rig.bone(*bone).name.clone();
                    let mask = !(1 << SWINGING_GROUP);
                    bodies.list.push(PmxRigidBody {
                        name: name.clone(),
                        bone: place(*bone),
                        shape,
                        size,
                        position: (start + end) / 2.0,
                        rotation: turn,
                        mass: (feel.mass.at(share) * length).max(LIGHTEST),
                        linear_damping: 1.0 - (-slows).exp(),
                        angular_damping: 1.0 - (-settles).exp(),
                        group: SWINGING_GROUP,
                        collision_mask: match swing.meets_swings {
                            true => u16::MAX,
                            false => mask,
                        },
                        ..body(PmxPhysics::Dynamic)
                    });
                    let own = bodies.list.len() - 1;
                    let widest = widest(swing, share);
                    bodies.joints.push(PmxJoint {
                        name,
                        english_name: String::new(),
                        kind: PmxJointKind::Spring6Dof.byte(),
                        bodies: (above, Some(own)),
                        position: start,
                        rotation: turn,
                        translation_limits: PmxLimits::default(),
                        rotation_limits: PmxLimits {
                            lower: -widest,
                            upper: widest,
                        },
                        translation_spring: Vec3::ZERO,
                        rotation_spring: Vec3::splat(stiffness[level].min(STIFFEST)),
                    });
                    held.push(Made {
                        body: own,
                        tip: end,
                        turn,
                    });
                }
                made.push(held);
            }
            for (index, strand) in made.iter().enumerate() {
                let [_, Some(next)] = swing.weave.beside(index, made.len()) else {
                    continue;
                };
                for (one, other) in strand.iter().zip(&made[next]) {
                    let width = one.tip.distance(other.tip);
                    let gives = Vec3::new(width * WEAVE_GIVES, width * WEAVE_GIVES, 0.0);
                    bodies.joints.push(PmxJoint {
                        name: format!("{}~", bodies.list[one.body].name),
                        english_name: String::new(),
                        kind: PmxJointKind::Spring6Dof.byte(),
                        bodies: (Some(one.body), Some(other.body)),
                        position: (one.tip + other.tip) / 2.0,
                        rotation: one.turn,
                        translation_limits: PmxLimits {
                            lower: Vec3::new(-width * WEAVE_FOLDS, -gives.y, -gives.x),
                            upper: Vec3::new(gives.x, gives.y, gives.x),
                        },
                        rotation_limits: PmxLimits {
                            lower: Vec3::splat(-FRAC_PI_2 * 0.9),
                            upper: Vec3::splat(FRAC_PI_2 * 0.9),
                        },
                        translation_spring: Vec3::ZERO,
                        rotation_spring: Vec3::ZERO,
                    });
                }
            }
        }
    }

    fn ends(&self, strand: &Traced, level: usize) -> (Vec3, Vec3) {
        let (_, bone) = &strand.bones[level];
        let start = self.rig.position(*bone);
        let end = match (strand.bones.get(level + 1), strand.tail) {
            (Some((_, next)), _) => self.rig.position(*next),
            (None, Some(tail)) => self.rig.rest(*bone).transform_point3(tail),
            (None, None) => start,
        };
        (start, end)
    }

    /// The springs, in MMD's units, that let every bone swing as often as the swing says with
    /// everything that hangs from it.
    fn stiffness(&self, swing: &Swing, strand: &Traced) -> Vec<f32> {
        let count = strand.lengths.len();
        let ends: Vec<(Vec3, Vec3)> = (0..count).map(|level| self.ends(strand, level)).collect();
        let mass = |level: usize| {
            (swing.feel.mass.at(along_strand(level, count)) * strand.lengths[level]).max(LIGHTEST)
        };
        (0..count)
            .map(|level| {
                let inertia: f32 = (level..count)
                    .map(|below| {
                        let middle = (ends[below].0 + ends[below].1) / 2.0;
                        let own = strand.lengths[below].powi(2) / 12.0;
                        mass(below) * (middle.distance_squared(ends[level].0) + own)
                    })
                    .sum();
                let rate = TAU * swing.feel.hertz.at(along_strand(level, count));
                inertia * rate * rate / (MMD_UNIT_SCALE * MMD_UNIT_SCALE)
            })
            .collect()
    }

    /// The board that fills the gaps to the strands beside this one.
    fn panel(
        &self,
        swing: &Swing,
        strands: &[Traced],
        strand: usize,
        level: usize,
    ) -> Option<Panel> {
        let middle = |strand: usize| {
            let strand = &strands[strand];
            let level = level.min(strand.lengths.len() - 1);
            let (start, end) = self.ends(strand, level);
            Some((start + end) / 2.0)
        };
        let (start, end) = self.ends(&strands[strand], level);
        let axis = (end - start).try_normalize()?;
        swing.weave.panel(strand, strands.len(), axis, middle)
    }

    fn wall(&self, collider: &ElementRef, bones: &Bones) -> Option<PmxRigidBody> {
        let (scope, held) = find_collider(self.document, collider)?;
        if held.inside {
            return None;
        }
        let index = self.rig.index(&held.bone.resolved(&scope))?;
        let frame = self.rig.rest(index) * glam::Mat4::from_quat(self.rig.axes(index));
        let (shape, size, position, rotation) = match held.shape {
            ColliderShape::Sphere { center, radius } => (
                PmxShape::Sphere,
                Vec3::new(radius, 0.0, 0.0),
                frame.transform_point3(center),
                Quat::IDENTITY,
            ),
            ColliderShape::Capsule { start, end, radius } => {
                let (start, end) = (frame.transform_point3(start), frame.transform_point3(end));
                let axis = (end - start).normalize_or(Vec3::Y);
                (
                    PmxShape::Capsule,
                    Vec3::new(radius, start.distance(end), 0.0),
                    (start + end) / 2.0,
                    Quat::from_rotation_arc(Vec3::Y, axis),
                )
            }
            ColliderShape::Plane { center, normal } => {
                let normal = frame.transform_vector3(normal).normalize_or(Vec3::Y);
                (
                    PmxShape::Box,
                    Vec3::splat(PLANE_REACH),
                    frame.transform_point3(center) - normal * PLANE_REACH,
                    Quat::from_rotation_arc(Vec3::Y, normal),
                )
            }
        };
        Some(PmxRigidBody {
            name: held.name.clone(),
            bone: bones.index.get(self.rig.place(index)).copied(),
            shape,
            size,
            position,
            rotation,
            group: BODY_GROUP,
            collision_mask: 1 << SWINGING_GROUP,
            ..body(PmxPhysics::Static)
        })
    }
}

fn widest(swing: &Swing, share: f32) -> Vec3 {
    match swing.limit.as_ref().map(|limit| &limit.range) {
        None => Vec3::new(WIDEST_TURN, TWIST, WIDEST_TURN),
        Some(SwingRange::Cone { angle }) => {
            let angle = angle.at(share).min(WIDEST_TURN);
            Vec3::new(angle, TWIST, angle)
        }
        Some(SwingRange::Hinge { angle }) => Vec3::new(angle.at(share).min(WIDEST_TURN), 0.0, 0.0),
        Some(SwingRange::Spherical { pitch, yaw }) => Vec3::new(
            pitch.at(share).min(WIDEST_TURN),
            TWIST,
            yaw.at(share).min(WIDEST_TURN),
        ),
    }
}

fn body(physics: PmxPhysics) -> PmxRigidBody {
    PmxRigidBody {
        name: String::new(),
        english_name: String::new(),
        bone: None,
        group: BODY_GROUP,
        collision_mask: 1 << SWINGING_GROUP,
        shape: PmxShape::Sphere,
        size: Vec3::ZERO,
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        mass: 1.0,
        linear_damping: 0.5,
        angular_damping: 0.5,
        restitution: 0.0,
        friction: 0.5,
        physics,
    }
}
