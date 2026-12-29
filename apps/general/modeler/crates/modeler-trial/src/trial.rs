use std::sync::Arc;

use glam::{Affine3A, FloatExt, Mat4, Quat, Vec3};
use rikka_humanoid::Anatomy;
use rikka_model_core::{Instance, Model, NodeId, Pose, Swings};
use rikka_physics_bones::{BoneDynamics, BoneRig, Environment, Pull, RigSource};
use rikka_physics_tailor::Wind;

use crate::act::{Act, Build, pose};
use crate::{Told, words};

pub(crate) const RATE: f32 = 60.0;
const MOST_STEPS: u32 = 4;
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

/// How the whole figure stands and where.
#[derive(Clone, Debug)]
struct Stance {
    pose: Pose,
    lift: f32,
    heading: f32,
    /// How fast it goes ahead.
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

/// A figure that moves and swings, sixty steps a second.
#[derive(Debug)]
pub struct Trial {
    instance: Instance,
    anatomy: Anatomy,
    rest: Vec<Mat4>,
    build: Build,
    dynamics: BoneDynamics,
    act: Act,
    time: f32,
    stance: Stance,
    before: Option<Stance>,
    clock: f64,
    owed: f32,
    shift: Vec3,
}

impl Trial {
    /// A figure at rest. `model` is what [`rikka_rk3d_convert::to_model`] shows.
    pub fn new(model: Arc<Model>) -> Told<Trial> {
        let anatomy = Anatomy::recognize(&model);
        let rest = model.world_transforms();
        let rig = Arc::new(BoneRig::from_model(&model, &anatomy));
        let mut instance = Instance::new(model);
        let mut dynamics = BoneDynamics::new(rig, RATE).map_err(words)?;
        instance.refresh();
        dynamics.reset(&mut instance).map_err(words)?;
        let stance = Stance::still(instance.pose().clone());
        Ok(Trial {
            build: Build::of(&anatomy, &rest),
            instance,
            anatomy,
            rest,
            dynamics,
            act: Act::default(),
            time: 0.0,
            before: Some(stance.clone()),
            stance,
            clock: 0.0,
            owed: 0.0,
            shift: Vec3::ZERO,
        })
    }

    /// Whether anything swings by what the model itself says.
    #[must_use]
    pub fn swings(&self) -> bool {
        !matches!(
            self.dynamics.rig().source(),
            RigSource::Empty | RigSource::Guess
        )
    }

    #[must_use]
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    /// Begins to do something else, out of what the figure does now.
    pub fn begin(&mut self, act: Act) {
        if self.act != act {
            self.before = Some(self.stance.clone());
            self.act = act;
            self.time = 0.0;
        }
    }

    /// Goes on with another version of the same model, whose bones are the same ones. The answer
    /// is `false` when they are not, and the caller begins anew.
    pub fn go_on_with(&mut self, model: &Arc<Model>) -> Told<bool> {
        let held = self.instance.model();
        let is_same = held.nodes.len() == model.nodes.len()
            && held.nodes.iter().zip(&model.nodes).all(|(one, other)| {
                one.name == other.name
                    && one.parent == other.parent
                    && one.transform == other.transform
            });
        if !is_same {
            return Ok(false);
        }
        let mut instance = Instance::new(Arc::clone(model));
        instance.set_transform(self.instance.transform());
        *instance.pose_mut() = self.instance.pose().clone();
        instance.refresh();
        self.anatomy = Anatomy::recognize(model);
        self.instance = instance;
        let rig = Arc::new(BoneRig::from_model(model, &self.anatomy));
        self.dynamics
            .retune(rig, &mut self.instance)
            .map_err(words)?;
        Ok(true)
    }

    /// Lets the same bones swing another way from now on, until the next version comes.
    pub fn tune(&mut self, swings: &Swings) -> Told<()> {
        let rig = Arc::new(BoneRig::from_swings(self.instance.model(), swings));
        self.dynamics.retune(rig, &mut self.instance).map_err(words)
    }

    /// Begins anew from rest.
    pub fn restart(&mut self) -> Told<()> {
        self.time = 0.0;
        self.shift = Vec3::ZERO;
        self.instance.set_transform(Mat4::IDENTITY);
        let model = Arc::clone(self.instance.model());
        self.instance.pose_mut().reset(&model);
        self.stance = Stance::still(self.instance.pose().clone());
        self.before = Some(self.stance.clone());
        self.instance.refresh();
        self.dynamics.reset(&mut self.instance).map_err(words)
    }

    /// Lets time pass, and tells whether anything moved.
    pub fn pass(&mut self, seconds: f32, hands: &Hands) -> Told<bool> {
        self.owed += seconds.max(0.0);
        let due = (self.owed * RATE).floor();
        let steps = (due as u32).min(MOST_STEPS);
        self.owed = match due > MOST_STEPS as f32 {
            true => 0.0,
            false => self.owed - due / RATE,
        };
        for _ in 0..steps {
            self.step(hands)?;
        }
        Ok(steps > 0)
    }

    /// One sixtieth of a second.
    pub fn step(&mut self, hands: &Hands) -> Told<()> {
        self.time += RATE.recip();
        self.clock += f64::from(RATE).recip();
        let model = Arc::clone(self.instance.model());
        let moment = self.build.moment(self.act, self.time);
        let mut stance = Stance {
            pose: pose(&model, &self.anatomy, &self.rest, &moment),
            lift: moment.lift,
            heading: moment.heading,
            pace: moment.pace,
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
        self.dynamics
            .step(&mut self.instance, &environment)
            .map_err(words)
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
