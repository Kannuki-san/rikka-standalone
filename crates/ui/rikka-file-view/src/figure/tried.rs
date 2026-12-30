use std::sync::Arc;

use rikka_gpu::Compute;
use rikka_model::{AnimationId, Garments, Model};
use rikka_physics_dress::{Dressed, Quality};
use rikka_physics_trial::{Act, Hands, Trial};
use rikka_renderer_3d::Frame;

#[derive(Debug, thiserror::Error)]
pub(crate) enum TryoutError {
    #[error(transparent)]
    Trial(#[from] rikka_physics_trial::Error),
    #[error(transparent)]
    Dress(#[from] rikka_physics_dress::Error),
    #[error("{0}")]
    Gpu(String),
}

type Result<T> = std::result::Result<T, TryoutError>;

pub(crate) type Computing = std::result::Result<Compute, String>;

#[derive(Debug)]
pub(crate) enum Tried {
    Bare(Box<Trial>),
    Dressed(Box<Dressed>),
}

impl Tried {
    pub(crate) fn new(model: Arc<Model>, compute: Option<Computing>) -> Result<Tried> {
        let has_cloth = model
            .extensions
            .get::<Garments>()
            .is_some_and(|garments| !garments.is_empty());
        Ok(match compute.filter(|_| has_cloth) {
            Some(compute) => {
                let compute = compute.map_err(TryoutError::Gpu)?;
                Tried::Dressed(Box::new(Dressed::new(&compute, model, Quality::Medium)?))
            }
            None => Tried::Bare(Box::new(Trial::new(model)?)),
        })
    }

    pub(crate) fn trial(&self) -> &Trial {
        match self {
            Tried::Bare(trial) => trial,
            Tried::Dressed(dressed) => dressed.trial(),
        }
    }

    pub(crate) fn play(&mut self, animation: AnimationId, from: f32) -> Result<()> {
        let trial = match self {
            Tried::Bare(trial) => trial,
            Tried::Dressed(dressed) => dressed.trial_mut(),
        };
        Ok(trial.play(animation, from)?)
    }

    pub(crate) fn begin(&mut self, act: Act) -> Result<()> {
        match self {
            Tried::Bare(trial) => trial.begin(act),
            Tried::Dressed(dressed) => dressed.begin(act)?,
        }
        Ok(())
    }

    pub(crate) fn pass(&mut self, seconds: f32, hands: &Hands) -> Result<bool> {
        Ok(match self {
            Tried::Bare(trial) => trial.pass(seconds, hands)?,
            Tried::Dressed(dressed) => dressed.pass(seconds, hands)?,
        })
    }

    pub(crate) fn restart(&mut self) -> Result<()> {
        match self {
            Tried::Bare(trial) => trial.restart()?,
            Tried::Dressed(dressed) => dressed.restart()?,
        }
        Ok(())
    }

    pub(crate) fn following(self, before: Option<Tried>) -> Option<Tried> {
        match (self, before) {
            (Tried::Bare(mut trial), Some(Tried::Bare(before))) => match trial.carry_on(*before) {
                Ok(_) => Some(Tried::Bare(trial)),
                Err(error) => {
                    tracing::warn!(%error, "trying the figure out anew");
                    None
                }
            },
            (tried, _) => Some(tried),
        }
    }

    pub(crate) fn fasteners(&self) -> Vec<Fastened> {
        let Tried::Dressed(dressed) = self else {
            return Vec::new();
        };
        dressed
            .fasteners()
            .iter()
            .enumerate()
            .map(|(index, fastener)| Fastened {
                name: fastener.name.clone(),
                title: fastener.title.clone(),
                is_closed: dressed.closed(index).is_some(),
            })
            .collect()
    }

    pub(crate) fn fasten(&mut self, name: &str, closed: bool) -> Result<()> {
        if let Tried::Dressed(dressed) = self {
            dressed.fasten(name, closed.then_some([0.0, 1.0]))?;
        }
        Ok(())
    }

    pub(crate) fn drape(&self, frame: &mut Frame) -> Result<Vec<Hung>> {
        let Tried::Dressed(dressed) = self else {
            return Ok(Vec::new());
        };
        Ok(dressed
            .drapes()?
            .iter()
            .map(|drape| (drape.node, frame.drape(&drape.buffer, &drape.ready)))
            .collect())
    }
}

pub(crate) type Hung = (rikka_model::NodeId, rikka_renderer_3d::Drape);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fastened {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) is_closed: bool,
}
