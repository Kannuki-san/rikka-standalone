use std::f32::consts::TAU;

use glam::Vec3;
use rikka_model_core::{Swings, along_strand};
use rikka_rk3d::{
    Curve, CurveKey, ElementRef, Feel, Immobile, Limit, LimitKind, PhysBone, PhysBoneIntegration,
    PhysBoneVersion, Profile, Swing, SwingLimit, SwingRange, VrmJoint,
};

use crate::unity_axes::{from_euler, to_euler};

/// The programs both formats are made for step sixty times a second.
const STEP: f32 = 1.0 / 60.0;
/// How fast wind takes a VRM spring along, whatever its drag.
const VRM_WIND: f32 = 3.0;
const MOST_DRAG: f32 = 0.999;
const LEAST_SPRING: f32 = 0.01;
const SHORTEST: f32 = 1.0e-3;

fn profile(values: impl IntoIterator<Item = f32>) -> Profile {
    Profile::through(&values.into_iter().collect::<Vec<f32>>())
}

/// The length of the pendulum everything from one bone to the tip makes, over that bone.
///
/// A VRM joint only pulls back its own bone, whatever hangs from it, while ours pull back all of
/// it. Both bend equally under the same push when a joint of ours turns that long a pendulum as
/// hard as the VRM joint turns its bone.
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

/// How chains of VRM joints feel. A joint swings with the bone it is the head of, so there is a
/// length for every joint that does.
pub(crate) fn feel_of_vrm(joints: &[VrmJoint], lengths: &[f32]) -> Feel {
    let swinging = || joints.iter().take(lengths.len());
    let air = |joint: &VrmJoint| -(1.0 - joint.drag.clamp(0.0, MOST_DRAG)).ln() / STEP;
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
        carried: Profile::from(0.0),
        air: profile(swinging().map(air)),
        wind: profile(swinging().map(|joint| match air(joint) {
            air if air > VRM_WIND * 0.1 => VRM_WIND / air,
            _ => 1.0,
        })),
        ..Feel::default()
    }
}

/// The joints that come closest to one strand of a swing.
pub(crate) fn vrm_of_swing(swing: &Swing, bones: &[ElementRef], lengths: &[f32]) -> Vec<VrmJoint> {
    let feel = &swing.feel;
    bones
        .iter()
        .take(lengths.len())
        .enumerate()
        .map(|(at, bone)| {
            let along = along_strand(at, lengths.len());
            let rate = TAU * feel.hertz.at(along);
            let loss = feel.air.at(along) + 2.0 * feel.damping.at(along) * rate;
            let sinks = feel.gravity.at(along) * (1.0 - feel.support.at(along));
            VrmJoint {
                bone: bone.clone(),
                radius: swing.radius.at(along),
                stiffness: rate * rate * STEP * pendulum(lengths, at),
                drag: 1.0 - (-loss * STEP).exp(),
                gravity_power: sinks.abs() * Swings::GRAVITY * STEP,
                limit: swing.limit.as_ref().map(|limit| limit_at(limit, along)),
                gravity_direction: match sinks < 0.0 {
                    true => Vec3::Y,
                    false => Vec3::NEG_Y,
                },
            }
        })
        .collect()
}

fn at(curve: &Curve, along: f32) -> f32 {
    curve.value * share(&curve.keys, along)
}

/// The value Unity reads from a curve: cubic between two keys, level beyond the ends.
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

/// How thick the bones of a strand are by a curve of Unity.
pub(crate) fn radius_of_physbone(curve: &Curve, count: usize) -> Profile {
    let radius = |index| at(curve, along_strand(index, count)).clamp(0.0, Swing::MOST_RADIUS);
    profile((0..count.max(1)).map(radius))
}

/// About how a PhysBone feels. VRChat does not say how it computes them, so this follows what its
/// guide says every value does.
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
        let stays = match bone.integration {
            PhysBoneIntegration::Simplified => 0.0,
            PhysBoneIntegration::Advanced => at(&bone.stiffness, along).clamp(0.0, 1.0),
        };
        (-kept.ln() + stays) / STEP
    };
    Feel {
        hertz: sampled(&|along, _| rate(along) / TAU),
        damping: sampled(&|along, _| (loss(along) / (2.0 * rate(along)).max(1.0)).min(10.0)),
        gravity: sampled(&|along, length| {
            let gravity = at(&bone.gravity, along);
            match bone.version {
                PhysBoneVersion::V1_0 => gravity / (STEP * Swings::GRAVITY),
                PhysBoneVersion::V1_1 => gravity * rate(along).powi(2) * length / Swings::GRAVITY,
            }
            .clamp(-Feel::MOST_GRAVITY, Feel::MOST_GRAVITY)
        }),
        support: sampled(&|along, _| at(&bone.gravity_falloff, along).clamp(0.0, 1.0)),
        carried: match bone.immobile_kind {
            Immobile::AllMotion => sampled(&|along, _| at(&bone.immobile, along).clamp(0.0, 1.0)),
            Immobile::World => Profile::from(0.0),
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

/// The curve through these values at even steps from the root to the tip.
pub(crate) fn curve(values: impl IntoIterator<Item = f32>) -> Curve {
    let Profile { value, keys } = profile(values);
    let slope = |from: usize, to: usize| {
        (keys[to].share - keys[from].share) / (keys[to].at - keys[from].at)
    };
    let keys = (0..keys.len())
        .map(|index| {
            let before = index.checked_sub(1).map(|from| slope(from, index));
            let after = (index + 1 < keys.len()).then(|| slope(index, index + 1));
            CurveKey {
                time: keys[index].at,
                value: keys[index].share,
                in_slope: before.or(after).unwrap_or(0.0),
                out_slope: after.or(before).unwrap_or(0.0),
            }
        })
        .collect();
    Curve { value, keys }
}

/// The PhysBone that comes closest to a swing. What only VRChat understands is kept.
pub(crate) fn physbone_of_swing(swing: &Swing, lengths: &[f32]) -> PhysBone {
    let feel = &swing.feel;
    let count = lengths.len();
    let sampled = |value: &dyn Fn(f32, f32) -> f32| {
        let values = lengths.iter().enumerate();
        curve(values.map(|(index, length)| value(along_strand(index, count), length.max(SHORTEST))))
    };
    let rate = |along: f32| TAU * feel.hertz.at(along);
    PhysBone {
        version: PhysBoneVersion::V1_1,
        integration: PhysBoneIntegration::Simplified,
        pull: sampled(&|along, _| (rate(along) * STEP).powi(2).min(1.0)),
        spring: sampled(&|along, _| {
            let loss = 2.0 * feel.damping.at(along) * rate(along) + feel.air.at(along);
            (-loss * STEP).exp()
        }),
        stiffness: Curve::from(0.0),
        gravity: sampled(&|along, length| {
            let turn = (rate(along).powi(2) * length).max(SHORTEST);
            (feel.gravity.at(along) * Swings::GRAVITY / turn).clamp(-1.0, 1.0)
        }),
        gravity_falloff: sampled(&|along, _| feel.support.at(along)),
        immobile_kind: Immobile::AllMotion,
        immobile: sampled(&|along, _| feel.carried.at(along)),
        radius_keys: sampled(&|along, _| swing.radius.at(along)).keys,
        max_stretch: sampled(&|along, _| feel.stretch.at(along)),
        max_squish: sampled(&|along, _| feel.squish.at(along)),
        limit: swing
            .limit
            .as_ref()
            .map_or_else(Limit::default, |limit| limit_of_swing(limit, count)),
        ..swing.physbone.clone().unwrap_or_default()
    }
}

fn limit_of_swing(limit: &SwingLimit, count: usize) -> Limit {
    let angle = |angle: &Profile| {
        curve((0..count.max(1)).map(|index| angle.at(along_strand(index, count)).to_degrees()))
    };
    let usual = Limit {
        rotation: to_euler(limit.rotation),
        ..Limit::default()
    };
    match &limit.range {
        SwingRange::Cone { angle: widest } => Limit {
            kind: LimitKind::Angle,
            max_angle_x: angle(widest),
            ..usual
        },
        SwingRange::Hinge { angle: widest } => Limit {
            kind: LimitKind::Hinge,
            max_angle_x: angle(widest),
            ..usual
        },
        SwingRange::Spherical { pitch, yaw } => Limit {
            kind: LimitKind::Polar,
            max_angle_x: angle(pitch),
            max_angle_z: angle(yaw),
            ..usual
        },
    }
}

/// One limit for a whole strand, when its joints turn about the same axes.
pub(crate) fn limit_of_vrm(joints: &[VrmJoint]) -> Option<SwingLimit> {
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

/// The limit at one place of a strand, with angles that no longer change.
pub(crate) fn limit_at(limit: &SwingLimit, along: f32) -> SwingLimit {
    let here = |angle: &Profile| Profile::from(angle.at(along));
    SwingLimit {
        range: match &limit.range {
            SwingRange::Cone { angle } => SwingRange::Cone { angle: here(angle) },
            SwingRange::Hinge { angle } => SwingRange::Hinge { angle: here(angle) },
            SwingRange::Spherical { pitch, yaw } => SwingRange::Spherical {
                pitch: here(pitch),
                yaw: here(yaw),
            },
        },
        rotation: limit.rotation,
    }
}
