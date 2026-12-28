use std::time::Duration;

use rikka_nt_setup::{Error, Outcome, Phase, Status};

use crate::failure::Failure;

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    /// How many bytes are there, and how many there will be.
    pub done: u64,
    pub total: u64,
    pub remaining: Option<Duration>,
}

impl Progress {
    pub(crate) const FIRST: Self = Self {
        phase: Phase::Preparing,
        done: 0,
        total: 0,
        remaining: None,
    };

    #[must_use]
    pub fn fraction(&self) -> Option<f64> {
        (self.total > 0).then_some(self.done as f64 / self.total as f64)
    }
}

/// How it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Running(Progress),
    /// Windows is there.
    Done,
    Failed(Failure),
}

impl Step {
    #[must_use]
    pub fn is_last(&self) -> bool {
        !matches!(self, Self::Running(_))
    }
}

impl From<&Status> for Step {
    fn from(status: &Status) -> Self {
        match &status.outcome {
            None => Self::Running(Progress {
                phase: status.phase,
                done: status.done,
                total: status.total,
                remaining: status.remaining,
            }),
            Some(Outcome::Finished(_)) => Self::Done,
            Some(Outcome::Failed(error)) if matches!(**error, Error::Installed) => Self::Done,
            Some(Outcome::Failed(error)) => Self::Failed(Failure::from(&**error)),
        }
    }
}
