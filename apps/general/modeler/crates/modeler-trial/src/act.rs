use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::{EulerRot, Mat4, Quat, Vec3};
use rikka_humanoid::Anatomy;
use rikka_model_core::{HumanBone, Model, Pose};

/// Something the figure does to show how it swings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Act {
    #[default]
    Stand,
    Walk,
    Turn,
    Jump,
    ShakeHead,
    Crouch,
}

impl Act {
    pub const ALL: [Act; 6] = [
        Act::Stand,
        Act::Walk,
        Act::Turn,
        Act::Jump,
        Act::ShakeHead,
        Act::Crouch,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Stand => "stand",
            Self::Walk => "walk",
            Self::Turn => "turn",
            Self::Jump => "jump",
            Self::ShakeHead => "shake-head",
            Self::Crouch => "crouch",
        }
    }

    /// How long it takes until it begins again.
    #[must_use]
    pub fn seconds(self) -> f32 {
        match self {
            Self::Stand => 1.0,
            Self::Walk => 1.1,
            Self::Turn => 3.0,
            Self::Jump => 2.0,
            Self::ShakeHead => 2.4,
            Self::Crouch => 3.0,
        }
    }
}

const ARM_SPREAD: f32 = 0.25;
const WALKING_PACE: f32 = 1.3;
const JUMP: f32 = 0.45;

/// How far the limbs of a figure are, for steps and squats that suit it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Build {
    thigh: f32,
    shin: f32,
}

/// Turns of bones around the axes of the model, and where the whole figure goes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Moment {
    turns: Vec<(HumanBone, Quat)>,
    pub(crate) lift: f32,
    pub(crate) heading: f32,
    /// How fast the figure walks. It stays where it is, and the air comes towards it instead.
    pub(crate) pace: f32,
}

fn degrees(x: f32, y: f32, z: f32) -> Quat {
    let [x, y, z] = [x, y, z].map(f32::to_radians);
    Quat::from_euler(EulerRot::ZYX, z, y, x)
}

/// Rises from 0 to 1 and stands still at both ends.
fn eased(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    share * share * share * (share * (share * 6.0 - 15.0) + 10.0)
}

impl Build {
    pub(crate) fn of(anatomy: &Anatomy, rest: &[Mat4]) -> Build {
        let at = |bone| Some(rest.get(anatomy.node(bone)?.index())?.w_axis.truncate());
        let apart = |one, other| Some(Vec3::distance(at(one)?, at(other)?));
        Build {
            thigh: apart(HumanBone::LeftUpperLeg, HumanBone::LeftLowerLeg).unwrap_or(0.4),
            shin: apart(HumanBone::LeftLowerLeg, HumanBone::LeftFoot).unwrap_or(0.4),
        }
    }

    /// Bends both legs so that the feet stay on the floor, by degrees of the thighs.
    fn squat(self, moment: &mut Moment, bend: f32) {
        let thigh = bend.to_radians();
        let shin = (self.thigh / self.shin * thigh.sin())
            .clamp(-1.0, 1.0)
            .asin();
        let knee = (thigh + shin).to_degrees();
        for (upper, lower, foot) in [
            (
                HumanBone::LeftUpperLeg,
                HumanBone::LeftLowerLeg,
                HumanBone::LeftFoot,
            ),
            (
                HumanBone::RightUpperLeg,
                HumanBone::RightLowerLeg,
                HumanBone::RightFoot,
            ),
        ] {
            moment.turns.push((upper, degrees(-bend, 0.0, 0.0)));
            moment.turns.push((lower, degrees(knee, 0.0, 0.0)));
            moment
                .turns
                .push((foot, degrees(-shin.to_degrees(), 0.0, 0.0)));
        }
        moment
            .turns
            .push((HumanBone::Spine, degrees(bend * 0.3, 0.0, 0.0)));
        moment.lift -= self.thigh * (1.0 - thigh.cos()) + self.shin * (1.0 - shin.cos());
    }

    pub(crate) fn moment(self, act: Act, time: f32) -> Moment {
        let share = (time / act.seconds()).fract();
        let phase = share * TAU;
        let mut moment = Moment::default();
        match act {
            Act::Stand => {}
            Act::Walk => {
                for (side, upper, lower, arm, forearm) in [
                    (
                        1.0,
                        HumanBone::LeftUpperLeg,
                        HumanBone::LeftLowerLeg,
                        HumanBone::LeftUpperArm,
                        HumanBone::LeftLowerArm,
                    ),
                    (
                        -1.0,
                        HumanBone::RightUpperLeg,
                        HumanBone::RightLowerLeg,
                        HumanBone::RightUpperArm,
                        HumanBone::RightLowerArm,
                    ),
                ] {
                    let stride = phase.sin() * side;
                    let lifts = (phase.cos() * side).max(0.0);
                    moment
                        .turns
                        .push((upper, degrees(-26.0 * stride - 8.0 * lifts, 0.0, 0.0)));
                    moment
                        .turns
                        .push((lower, degrees(6.0 + 48.0 * lifts, 0.0, 0.0)));
                    moment.turns.push((arm, degrees(22.0 * stride, 0.0, 0.0)));
                    moment.turns.push((forearm, degrees(-14.0, 0.0, 0.0)));
                }
                moment
                    .turns
                    .push((HumanBone::Hips, degrees(0.0, 5.0 * phase.sin(), 0.0)));
                moment
                    .turns
                    .push((HumanBone::Spine, degrees(2.0, -9.0 * phase.sin(), 0.0)));
                moment.lift = -0.02 * (phase * 2.0).cos().abs();
                moment.pace = WALKING_PACE;
            }
            Act::Turn => {
                let (there, back) = (eased(share * 4.0), eased(share * 4.0 - 2.0));
                moment.heading = PI * (there - back);
            }
            Act::Jump => {
                let (crouch, flight, land) = (0.3, 0.6, 0.75);
                if share < crouch {
                    self.squat(&mut moment, 45.0 * eased(share / crouch * 1.4));
                } else if share < flight {
                    let up = (share - crouch) / (flight - crouch);
                    self.squat(&mut moment, 45.0 * (1.0 - eased(up * 5.0)));
                    moment.lift += JUMP * 4.0 * up * (1.0 - up);
                } else if share < land {
                    let down = (share - flight) / (land - flight);
                    self.squat(&mut moment, 40.0 * eased(down * 2.0));
                } else {
                    let rise = (share - land) / (1.0 - land);
                    self.squat(&mut moment, 40.0 * (1.0 - eased(rise)));
                }
            }
            Act::ShakeHead => {
                let (turn, nod) = match share < 0.5 {
                    true => ((share * 4.0 * TAU).sin() * 50.0, 0.0),
                    false => (0.0, (share * 4.0 * TAU).sin() * 28.0),
                };
                moment
                    .turns
                    .push((HumanBone::Neck, degrees(nod * 0.4, turn * 0.4, 0.0)));
                moment
                    .turns
                    .push((HumanBone::Head, degrees(nod * 0.6, turn * 0.6, 0.0)));
            }
            Act::Crouch => {
                let depth = eased((share * 2.0 - 0.1) * 1.6).min(1.0 - eased(share * 5.0 - 3.6));
                self.squat(&mut moment, 88.0 * depth);
            }
        }
        moment
    }
}

/// Puts a moment on the rest of a model, with the arms hanging down.
pub(crate) fn pose(model: &Model, anatomy: &Anatomy, rest: &[Mat4], moment: &Moment) -> Pose {
    let mut pose = Pose::rest(model);
    let turn_of = |world: &Mat4| world.to_scale_rotation_translation().1;
    let position = |bone| {
        let node = anatomy.node(bone)?;
        Some(rest.get(node.index())?.w_axis.truncate())
    };
    let facing = Quat::from_rotation_arc(Vec3::Z, anatomy.forward());
    let mut turns = moment.turns.clone();
    for (upper, lower, side) in [
        (HumanBone::LeftUpperArm, HumanBone::LeftLowerArm, 1.0),
        (HumanBone::RightUpperArm, HumanBone::RightLowerArm, -1.0),
    ] {
        let (Some(from), Some(to)) = (position(upper), position(lower)) else {
            continue;
        };
        let along = facing.inverse() * (to - from).normalize_or(Vec3::NEG_Y);
        let hangs = Vec3::new(side * ARM_SPREAD, -1.0, 0.0).normalize();
        let down = match along.angle_between(hangs) < FRAC_PI_2 * 1.4 {
            true => Quat::from_rotation_arc(along, hangs),
            false => Quat::IDENTITY,
        };
        match turns.iter_mut().find(|(bone, _)| *bone == upper) {
            Some((_, turn)) => *turn *= down,
            None => turns.push((upper, down)),
        }
    }
    for (bone, turn) in turns {
        let Some(node) = anatomy.node(bone) else {
            continue;
        };
        let above = model.node(node).parent;
        let above = above.and_then(|above| rest.get(above.index()));
        let above = above.map_or(Quat::IDENTITY, turn_of);
        let turn = facing * turn * facing.inverse();
        if let Some(local) = pose.local_mut(node) {
            local.rotation = (above.inverse() * turn * above * local.rotation).normalize();
        }
    }
    pose
}
