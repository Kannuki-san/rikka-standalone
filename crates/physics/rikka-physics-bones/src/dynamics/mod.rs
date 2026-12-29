mod air;
mod hand;
mod rigid;
mod springs;
mod strands;

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use rikka_model_core::{Instance, NodeId, Swings};
use rikka_physics_tailor::Wind;

use crate::error::{Error, Result};
use crate::rig::{BoneRig, Engine};
use rigid::RigidDynamics;
use springs::SpringDynamics;
use strands::StrandDynamics;

const RATES: std::ops::RangeInclusive<f32> = 15.0..=480.0;

/// The gravity models are made for, in metres per second squared.
pub const REFERENCE_GRAVITY: f32 = Swings::GRAVITY;

/// A hand on a swinging bone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    pub node: NodeId,
    /// The place that is held, in the space of the bone.
    pub at: Vec3,
    /// Where the hand is in the world.
    pub to: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Environment<'a> {
    pub gravity: Vec3,
    pub wind: Wind,
    pub clock: f64,
    pub held: &'a [NodeId],
    pub pull: Option<Pull>,
}

#[derive(Debug)]
enum Simulation {
    Idle,
    Rigid(Box<RigidDynamics>),
    Springs(SpringDynamics),
    Strands(Box<StrandDynamics>),
}

impl Simulation {
    fn new(rig: &BoneRig, rate: f32) -> Result<Simulation> {
        Ok(match rig.engine() {
            Engine::Empty => Simulation::Idle,
            Engine::Rigid(rigid) => Simulation::Rigid(Box::new(RigidDynamics::new(rigid, rate)?)),
            Engine::Springs(springs) => Simulation::Springs(SpringDynamics::new(springs, rate)),
            Engine::Strands(strands) => {
                Simulation::Strands(Box::new(StrandDynamics::new(strands, rate)?))
            }
        })
    }
}

#[derive(Debug)]
pub struct BoneDynamics {
    rig: Arc<BoneRig>,
    simulation: Simulation,
    rate: f32,
}

impl BoneDynamics {
    pub fn new(rig: Arc<BoneRig>, rate: f32) -> Result<BoneDynamics> {
        if !RATES.contains(&rate) {
            return Err(Error::Rate(rate));
        }
        Ok(BoneDynamics {
            simulation: Simulation::new(&rig, rate)?,
            rig,
            rate,
        })
    }

    /// Goes on with another rig of the same model, in the pose the instance has. Bones both rigs
    /// drive keep their movement when both come from [`rikka_model_core::Swings`]; otherwise all
    /// begins anew.
    pub fn retune(&mut self, rig: Arc<BoneRig>, instance: &mut Instance) -> Result<()> {
        let mut simulation = Simulation::new(&rig, self.rate)?;
        let is_carried = match (
            &mut simulation,
            &self.simulation,
            rig.engine(),
            self.rig.engine(),
        ) {
            (
                Simulation::Strands(new),
                Simulation::Strands(old),
                Engine::Strands(after),
                Engine::Strands(before),
            ) => {
                new.carry_on(after, instance, old, before)?;
                true
            }
            _ => false,
        };
        (self.rig, self.simulation) = (rig, simulation);
        match is_carried {
            true => instance.refresh(),
            false => self.reset(instance)?,
        }
        Ok(())
    }

    #[must_use]
    pub fn rig(&self) -> &Arc<BoneRig> {
        &self.rig
    }

    /// Begins anew in the pose the instance has.
    pub fn reset(&mut self, instance: &mut Instance) -> Result<()> {
        match (&mut self.simulation, self.rig.engine()) {
            (Simulation::Rigid(dynamics), _) => {
                dynamics.reset(instance)?;
                instance.clear_driven();
            }
            (Simulation::Springs(dynamics), Engine::Springs(rig)) => {
                dynamics.reset(rig, instance);
                instance.clear_driven();
            }
            (Simulation::Strands(dynamics), Engine::Strands(rig)) => {
                dynamics.reset(rig, instance)?;
            }
            _ => instance.clear_driven(),
        }
        instance.refresh();
        Ok(())
    }

    pub fn step(&mut self, instance: &mut Instance, environment: &Environment<'_>) -> Result<()> {
        match (&mut self.simulation, self.rig.engine()) {
            (Simulation::Rigid(dynamics), _) => dynamics.step(instance, environment)?,
            (Simulation::Springs(dynamics), Engine::Springs(rig)) => {
                dynamics.step(rig, instance, environment);
            }
            (Simulation::Strands(dynamics), Engine::Strands(rig)) => {
                dynamics.step(rig, instance, environment)?;
            }
            _ => return Ok(()),
        }
        instance.refresh();
        Ok(())
    }

    #[must_use]
    pub fn motion(&self) -> f32 {
        match &self.simulation {
            Simulation::Idle => 0.0,
            Simulation::Rigid(dynamics) => dynamics.motion(),
            Simulation::Springs(dynamics) => dynamics.motion(),
            Simulation::Strands(dynamics) => dynamics.motion(),
        }
    }
}

fn rotation_of(world: Mat4) -> Quat {
    let (_, rotation, _) = world.to_scale_rotation_translation();
    rotation.normalize()
}
