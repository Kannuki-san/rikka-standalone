use std::collections::BTreeSet;
use std::sync::Arc;

use glam::{Affine3A, FloatExt, Mat4, Quat, Vec3};
use rikka_humanoid::Anatomy;
use rikka_model_core::{AnimationId, HumanBone, Instance, Model, NodeId, Pose, Swings};
use rikka_physics_bones::{
    BoneDynamics, BoneRig, Environment, Pull, Result, RigBone, RigShape, RigSource,
};
use rikka_physics_tailor::Wind;

use crate::act::{Act, Arms, Build, pose};

const RATE: f32 = Trial::RATE;
const CHANGE: f32 = 0.4;

/// What a person does to the figure meanwhile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hands {
    pub wind: Wind,
    pub gravity: f32,
    /// Where the figure is dragged to.
    pub shift: Vec3,
    pub pull: Option<Pull>,
}

impl Default for Hands {
    fn default() -> Hands {
        Hands {
            wind: Wind::CALM,
            gravity: 1.0,
            shift: Vec3::ZERO,
            pull: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Stance {
    pose: Pose,
    lift: f32,
    heading: f32,
    pace: f32,
}

impl Stance {
    fn still(pose: Pose) -> Stance {
        Stance {
            pose,
            lift: 0.0,
            heading: 0.0,
            pace: 0.0,
        }
    }

    fn towards(&self, other: &Stance, share: f32) -> Stance {
        let mut pose = self.pose.clone();
        pose.blend(&other.pose, share);
        Stance {
            pose,
            lift: self.lift.lerp(other.lift, share),
            heading: self.heading.lerp(other.heading, share),
            pace: self.pace.lerp(other.pace, share),
        }
    }
}

/// Where a swinging bone is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reached {
    pub node: NodeId,
    pub ends: [Vec3; 2],
    pub world: Mat4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Playing {
    Act(Act),
    Clip(AnimationId),
}

/// A figure that moves and swings, sixty steps a second.
#[derive(Debug)]
pub struct Trial {
    instance: Instance,
    anatomy: Anatomy,
    rest: Vec<Mat4>,
    build: Build,
    dynamics: BoneDynamics,
    bones: Vec<RigBone>,
    shapes: Vec<RigShape>,
    skeleton: Vec<[NodeId; 2]>,
    playing: Playing,
    arms: Arms,
    time: f32,
    stance: Stance,
    before: Option<Stance>,
    clock: f64,
    owed: f32,
    shift: Vec3,
}

impl Trial {
    /// Steps in a second.
    pub const RATE: f32 = 60.0;

    /// How many steps one call to [`Trial::pass`] takes at most. It lets go of the rest.
    pub const MOST_STEPS: u32 = 4;

    /// A figure at rest.
    pub fn new(model: Arc<Model>) -> Result<Trial> {
        let anatomy = Anatomy::recognize(&model);
        let rest = model.world_transforms();
        let rig = Arc::new(BoneRig::from_model(&model, &anatomy));
        let bones = rig.bones();
        let shapes = rig.shapes();
        let skeleton = skeleton(&model, &bones);
        let mut instance = Instance::new(model);
        let mut dynamics = BoneDynamics::new(rig, RATE)?;
        instance.refresh();
        dynamics.reset(&mut instance)?;
        let stance = Stance::still(instance.pose().clone());
        Ok(Trial {
            build: Build::of(&anatomy, &rest),
            instance,
            anatomy,
            rest,
            dynamics,
            bones,
            shapes,
            skeleton,
            playing: Playing::Act(Act::default()),
            arms: Arms::default(),
            time: 0.0,
            before: Some(stance.clone()),
            stance,
            clock: 0.0,
            owed: 0.0,
            shift: Vec3::ZERO,
        })
    }

    /// Which way the figure faces at rest.
    #[must_use]
    pub fn forward(&self) -> Vec3 {
        self.anatomy.forward()
    }

    /// How tall the figure is at rest, in metres.
    #[must_use]
    pub fn height(&self) -> f32 {
        self.instance.model().bounds().size().y
    }

    #[must_use]
    pub fn rig(&self) -> &BoneRig {
        self.dynamics.rig()
    }

    /// Whether anything swings by what the model itself says.
    #[must_use]
    pub fn swings(&self) -> bool {
        !matches!(self.rig().source(), RigSource::Empty | RigSource::Guess)
    }

    /// Whether the figure has the legs to walk, jump and crouch with.
    #[must_use]
    pub fn has_legs(&self) -> bool {
        [
            HumanBone::Hips,
            HumanBone::LeftUpperLeg,
            HumanBone::LeftLowerLeg,
            HumanBone::RightUpperLeg,
            HumanBone::RightLowerLeg,
        ]
        .into_iter()
        .all(|bone| self.anatomy.node(bone).is_some())
    }

    /// Where every swinging bone is now.
    pub fn reached(&self) -> impl Iterator<Item = Reached> + '_ {
        self.bones.iter().map(|bone| {
            let world = self.instance.transform() * self.instance.world(bone.node);
            Reached {
                node: bone.node,
                ends: [Vec3::ZERO, bone.end].map(|end| world.transform_point3(end)),
                world,
            }
        })
    }

    pub(crate) fn shapes(&self) -> &[RigShape] {
        &self.shapes
    }

    pub(crate) fn skeleton(&self) -> &[[NodeId; 2]] {
        &self.skeleton
    }

    #[must_use]
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    /// Begins to do something else, out of what the figure does now.
    pub fn begin(&mut self, act: Act) {
        self.turn_to(Playing::Act(act));
    }

    /// Holds the arms another way during acts, out of where they are now. The act begins anew.
    pub fn hold_arms(&mut self, arms: Arms) {
        if self.arms != arms {
            self.arms = arms;
            self.before = Some(self.stance.clone());
            self.time = 0.0;
        }
    }

    /// Whether it does one of the acts instead of playing an animation.
    #[must_use]
    pub fn is_acting(&self) -> bool {
        matches!(self.playing, Playing::Act(_))
    }

    /// Plays an animation of the model from a moment on, out of what the figure does now. While
    /// it plays already, only another moment changes anything, and begins the swinging anew there.
    pub fn play(&mut self, animation: AnimationId, from: f32) -> Result<()> {
        if self.turn_to(Playing::Clip(animation)) {
            self.instance.play(animation);
            self.instance.player_mut().seek(from);
            return Ok(());
        }
        self.instance.player_mut().seek(from);
        self.stance = self.clip_stance();
        self.before = None;
        self.settle()
    }

    fn turn_to(&mut self, playing: Playing) -> bool {
        let is_new = self.playing != playing;
        if is_new {
            self.before = Some(self.stance.clone());
            self.playing = playing;
            self.time = 0.0;
        }
        is_new
    }

    fn settle(&mut self) -> Result<()> {
        self.instance.pose_mut().clone_from(&self.stance.pose);
        self.instance.refresh();
        self.dynamics.reset(&mut self.instance)
    }

    fn clip_stance(&self) -> Stance {
        let model = self.instance.model();
        let mut pose = Pose::rest(model);
        self.instance.player().apply(model, &mut pose);
        Stance::still(pose)
    }

    /// Goes on from where another trial is, when that is of a version of the same model with the
    /// same bones and goes through an act. The answer is `false`, and nothing changes, when not.
    pub fn carry_on(&mut self, before: Trial) -> Result<bool> {
        let (held, model) = (before.instance.model(), self.instance.model());
        let is_same = held.nodes.len() == model.nodes.len()
            && held.nodes.iter().zip(&model.nodes).all(|(one, other)| {
                one.name == other.name
                    && one.parent == other.parent
                    && one.transform == other.transform
            });
        if !is_same || !matches!(before.playing, Playing::Act(_)) {
            return Ok(false);
        }
        self.instance.set_transform(before.instance.transform());
        self.instance.pose_mut().clone_from(before.instance.pose());
        self.instance.refresh();
        let rig = Arc::clone(self.dynamics.rig());
        self.dynamics = before.dynamics;
        self.dynamics.retune(rig, &mut self.instance)?;
        self.playing = before.playing;
        self.arms = before.arms;
        self.time = before.time;
        self.stance = before.stance;
        self.before = before.before;
        self.clock = before.clock;
        self.owed = before.owed;
        self.shift = before.shift;
        Ok(true)
    }

    /// Begins anew from rest.
    pub fn restart(&mut self) -> Result<()> {
        self.time = 0.0;
        self.arms = Arms::default();
        self.instance.player_mut().seek(0.0);
        self.shift = Vec3::ZERO;
        self.instance.set_transform(Mat4::IDENTITY);
        let model = Arc::clone(self.instance.model());
        self.instance.pose_mut().reset(&model);
        self.stance = Stance::still(self.instance.pose().clone());
        self.before = Some(self.stance.clone());
        self.settle()
    }

    /// How many steps are due after some time passed, for callers that take them themselves.
    pub fn due(&mut self, seconds: f32) -> u32 {
        self.owed += seconds.max(0.0);
        let due = (self.owed * RATE).floor();
        self.owed = match due > Trial::MOST_STEPS as f32 {
            true => 0.0,
            false => self.owed - due / RATE,
        };
        (due as u32).min(Trial::MOST_STEPS)
    }

    /// Lets time pass, and tells whether anything moved.
    pub fn pass(&mut self, seconds: f32, hands: &Hands) -> Result<bool> {
        let steps = self.due(seconds);
        for _ in 0..steps {
            self.step(hands)?;
        }
        Ok(steps > 0)
    }

    /// One sixtieth of a second.
    pub fn step(&mut self, hands: &Hands) -> Result<()> {
        self.time += RATE.recip();
        self.clock += f64::from(RATE).recip();
        let mut stance = match self.playing {
            Playing::Act(act) => {
                let mut moment = self.build.moment(act, self.time);
                moment.arms = self.arms;
                Stance {
                    pose: pose(self.instance.model(), &self.anatomy, &self.rest, &moment),
                    lift: moment.lift,
                    heading: moment.heading,
                    pace: moment.pace,
                }
            }
            Playing::Clip(_) => {
                self.instance.player_mut().advance(RATE.recip());
                self.clip_stance()
            }
        };
        if let Some(before) = &self.before {
            let share = (self.time / CHANGE).min(1.0);
            let share = share * share * (3.0 - 2.0 * share);
            stance = before.towards(&stance, share);
            if share >= 1.0 {
                self.before = None;
            }
        }
        self.instance.pose_mut().clone_from(&stance.pose);
        self.shift = self.shift.lerp(hands.shift, 0.5);
        let at = self.shift + Vec3::Y * stance.lift;
        let turn = Quat::from_rotation_y(stance.heading);
        self.stance = stance;
        self.instance
            .set_transform(Mat4::from_rotation_translation(turn, at));
        self.instance.refresh();
        let ahead = turn * self.anatomy.forward();
        let environment = Environment {
            gravity: Vec3::NEG_Y * Swings::GRAVITY * hands.gravity,
            wind: headwind(hands.wind, ahead * -self.stance.pace),
            clock: self.clock,
            held: &[],
            pull: hands.pull,
        };
        self.dynamics.step(&mut self.instance, &environment)
    }

    /// Where a bone is now, moved by everything but the place of the whole figure.
    #[must_use]
    pub fn local(&self, node: NodeId) -> Affine3A {
        let model = self.instance.model();
        let world = self.instance.world(node);
        let above = model.node(node).parent;
        let above = above.map_or(Mat4::IDENTITY, |above| self.instance.world(above));
        Affine3A::from_mat4(above.inverse() * world)
    }
}

fn skeleton(model: &Model, swinging: &[RigBone]) -> Vec<[NodeId; 2]> {
    let joints = model.skins.iter().flat_map(|skin| &skin.joints);
    let joints: BTreeSet<NodeId> = joints.copied().collect();
    let swinging: BTreeSet<NodeId> = swinging.iter().map(|bone| bone.node).collect();
    let links = joints.iter().filter_map(|&joint| {
        let above = model.node(joint).parent?;
        (joints.contains(&above) && !swinging.contains(&above)).then_some([above, joint])
    });
    links.collect()
}

fn headwind(wind: Wind, against: Vec3) -> Wind {
    if against == Vec3::ZERO {
        return wind;
    }
    let sum = wind.direction.normalize_or_zero() * wind.speed + against;
    let speed = sum.length();
    match sum.try_normalize() {
        Some(direction) => Wind {
            direction,
            speed,
            ..wind
        },
        None => Wind::CALM,
    }
}
