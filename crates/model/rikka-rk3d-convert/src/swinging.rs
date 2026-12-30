use std::f32::consts::TAU;

use glam::Vec3;
use rikka_model_core::{Swings, along_strand};
use rikka_rk3d::{Feel, Profile, Swing, SwingLimit, SwingRange};

use crate::unity_axes::from_euler;

const STEP: f32 = 1.0 / 60.0;
const VRM_WIND: f32 = 3.0;
const MOST_DRAG: f32 = 0.999;
const LEAST_SPRING: f32 = 0.01;
const SHORTEST: f32 = 1.0e-3;

#[derive(Clone, Debug)]
pub(crate) struct SpringJoint {
    pub(crate) radius: f32,
    pub(crate) stiffness: f32,
    pub(crate) drag: f32,
    pub(crate) gravity_power: f32,
    pub(crate) gravity_direction: Vec3,
    pub(crate) limit: Option<SwingLimit>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Curve {
    pub(crate) value: f32,
    pub(crate) keys: Vec<CurveKey>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CurveKey {
    pub(crate) time: f32,
    pub(crate) value: f32,
    pub(crate) in_slope: f32,
    pub(crate) out_slope: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LimitKind {
    None,
    Angle,
    Hinge,
    Polar,
}

#[derive(Clone, Debug)]
pub(crate) struct Limit {
    pub(crate) kind: LimitKind,
    pub(crate) max_angle_x: Curve,
    pub(crate) max_angle_z: Curve,
    pub(crate) rotation: Vec3,
}

#[derive(Clone, Debug)]
pub(crate) struct PhysBone {
    pub(crate) is_first_version: bool,
    pub(crate) is_advanced: bool,
    pub(crate) pull: Curve,
    pub(crate) spring: Curve,
    pub(crate) stiffness: Curve,
    pub(crate) gravity: Curve,
    pub(crate) gravity_falloff: Curve,
    pub(crate) immobile: Curve,
    pub(crate) is_immobile_in_world_only: bool,
    pub(crate) max_stretch: Curve,
    pub(crate) max_squish: Curve,
}

fn profile(values: impl IntoIterator<Item = f32>) -> Profile {
    Profile::through(&values.into_iter().collect::<Vec<f32>>())
}

fn pendulum(lengths: &[f32], at: usize) -> f32 {
    let (mut from, mut lever, mut inertia) = (0.0, 0.0, 0.0);
    for length in lengths[at..].iter().map(|length| length.max(SHORTEST)) {
        let middle = from + length * 0.5;
        lever += length * middle;
        inertia += length * (middle * middle + length * length / 12.0);
        from += length;
    }
    inertia / lever
}

pub(crate) fn feel_of_vrm(joints: &[SpringJoint], lengths: &[f32], has_center: bool) -> Feel {
    let swinging = || joints.iter().take(lengths.len());
    let air = |joint: &SpringJoint| -(1.0 - joint.drag.clamp(0.0, MOST_DRAG)).ln() / STEP;
    Feel {
        hertz: profile(swinging().enumerate().map(|(at, joint)| {
            let rate = (joint.stiffness.max(0.0) / (STEP * pendulum(lengths, at))).sqrt();
            (rate / TAU).min(Feel::MOST_HERTZ)
        })),
        damping: Profile::from(0.0),
        gravity: profile(swinging().map(|joint| {
            let gravity = joint.gravity_power * -joint.gravity_direction.y;
            (gravity / (STEP * Swings::GRAVITY)).clamp(-Feel::MOST_GRAVITY, Feel::MOST_GRAVITY)
        })),
        support: Profile::from(0.0),
        carried: Profile::from(f32::from(has_center)),
        air: profile(swinging().map(air)),
        wind: profile(swinging().map(|joint| match air(joint) {
            air if air > VRM_WIND * 0.1 => VRM_WIND / air,
            _ => 1.0,
        })),
        ..Feel::default()
    }
}

fn at(curve: &Curve, along: f32) -> f32 {
    curve.value * share(&curve.keys, along)
}

fn share(keys: &[CurveKey], along: f32) -> f32 {
    let after = keys.partition_point(|key| key.time <= along);
    let before = after.checked_sub(1).and_then(|before| keys.get(before));
    match (before, keys.get(after)) {
        (Some(one), Some(other)) => {
            let span = other.time - one.time;
            let t = (along - one.time) / span;
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * one.value
                + (t3 - 2.0 * t2 + t) * span * one.out_slope
                + (3.0 * t2 - 2.0 * t3) * other.value
                + (t3 - t2) * span * other.in_slope
        }
        (Some(only), None) | (None, Some(only)) => only.value,
        (None, None) => 1.0,
    }
}

pub(crate) fn radius_of_physbone(curve: &Curve, count: usize) -> Profile {
    let radius = |index| at(curve, along_strand(index, count)).clamp(0.0, Swing::MOST_RADIUS);
    profile((0..count.max(1)).map(radius))
}

pub(crate) fn feel_of_physbone(bone: &PhysBone, lengths: &[f32]) -> Feel {
    let sampled = |value: &dyn Fn(f32, f32) -> f32| {
        let count = lengths.len();
        let values = lengths.iter().enumerate();
        profile(
            values.map(|(index, length)| value(along_strand(index, count), length.max(SHORTEST))),
        )
    };
    let rate = |along: f32| at(&bone.pull, along).clamp(0.0, 1.0).sqrt() / STEP;
    let loss = |along: f32| {
        let kept = at(&bone.spring, along).clamp(LEAST_SPRING, 1.0);
        let stays = match bone.is_advanced {
            false => 0.0,
            true => at(&bone.stiffness, along).clamp(0.0, 1.0),
        };
        (-kept.ln() + stays) / STEP
    };
    Feel {
        hertz: sampled(&|along, _| rate(along) / TAU),
        damping: sampled(&|along, _| (loss(along) / (2.0 * rate(along)).max(1.0)).min(10.0)),
        gravity: sampled(&|along, length| {
            let gravity = at(&bone.gravity, along);
            match bone.is_first_version {
                true => gravity / (STEP * Swings::GRAVITY),
                false => gravity * rate(along).powi(2) * length / Swings::GRAVITY,
            }
            .clamp(-Feel::MOST_GRAVITY, Feel::MOST_GRAVITY)
        }),
        support: sampled(&|along, _| at(&bone.gravity_falloff, along).clamp(0.0, 1.0)),
        carried: match bone.is_immobile_in_world_only {
            false => sampled(&|along, _| at(&bone.immobile, along).clamp(0.0, 1.0)),
            true => Profile::from(0.0),
        },
        air: Profile::from(0.5),
        stretch: sampled(&|along, _| at(&bone.max_stretch, along).clamp(0.0, 10.0)),
        squish: sampled(&|along, _| at(&bone.max_squish, along).clamp(0.0, 1.0)),
        ..Feel::default()
    }
}

pub(crate) fn limit_of_physbone(limit: &Limit, count: usize) -> Option<SwingLimit> {
    let angle = |curve: &Curve| {
        profile((0..count.max(1)).map(|index| {
            let degrees = at(curve, along_strand(index, count)).clamp(0.0, 180.0);
            degrees.to_radians()
        }))
    };
    let range = match limit.kind {
        LimitKind::None => return None,
        LimitKind::Angle => SwingRange::Cone {
            angle: angle(&limit.max_angle_x),
        },
        LimitKind::Hinge => SwingRange::Hinge {
            angle: angle(&limit.max_angle_x),
        },
        LimitKind::Polar => SwingRange::Spherical {
            pitch: angle(&limit.max_angle_x),
            yaw: angle(&limit.max_angle_z),
        },
    };
    Some(SwingLimit {
        range,
        rotation: from_euler(limit.rotation).normalize(),
    })
}

pub(crate) fn limit_of_vrm(joints: &[SpringJoint]) -> Option<SwingLimit> {
    const OPEN: f32 = std::f32::consts::PI;
    let limits: Vec<Option<&SwingLimit>> =
        joints.iter().map(|joint| joint.limit.as_ref()).collect();
    let first = limits.iter().flatten().next()?;
    let angles = |read: fn(&SwingRange) -> Option<f32>, open: f32| {
        let angle = |limit: &Option<&SwingLimit>| match limit {
            Some(limit) if limit.rotation == first.rotation => read(&limit.range),
            Some(_) => None,
            None => Some(open),
        };
        let angles: Option<Vec<f32>> = limits.iter().map(angle).collect();
        angles.map(|angles| Profile::through(&angles))
    };
    let range = match &first.range {
        SwingRange::Cone { .. } => SwingRange::Cone {
            angle: angles(
                |range| match range {
                    SwingRange::Cone { angle } => Some(angle.at(0.0)),
                    _ => None,
                },
                OPEN,
            )?,
        },
        SwingRange::Hinge { .. } => SwingRange::Hinge {
            angle: angles(
                |range| match range {
                    SwingRange::Hinge { angle } => Some(angle.at(0.0)),
                    _ => None,
                },
                OPEN,
            )?,
        },
        SwingRange::Spherical { .. } => SwingRange::Spherical {
            pitch: angles(
                |range| match range {
                    SwingRange::Spherical { pitch, .. } => Some(pitch.at(0.0)),
                    _ => None,
                },
                OPEN,
            )?,
            yaw: angles(
                |range| match range {
                    SwingRange::Spherical { yaw, .. } => Some(yaw.at(0.0)),
                    _ => None,
                },
                OPEN / 2.0,
            )?,
        },
    };
    Some(SwingLimit {
        range,
        rotation: first.rotation,
    })
}
