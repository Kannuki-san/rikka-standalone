use std::sync::Arc;

use glam::Vec3;

use crate::asset::{Limb, PieceKey};
use crate::pick::ParticlePick;

pub const MAX_GRABS: usize = 16;

#[derive(Clone, Debug)]
pub struct Grab {
    pub id: u64,
    pub pick: Arc<ParticlePick>,
    pub point: Vec3,
    pub strength: f32,
}

/// What acts on one figure's cloth during a step, beyond its pose and the wind.
#[derive(Clone, Debug, Default)]
pub struct Handling {
    pub grabs: Vec<Grab>,
    pub touches: Vec<Touch>,
    pub fastenings: Vec<Fastening>,
    pub closings: Vec<Closing>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm {
    Left,
    Right,
}

impl Arm {
    pub const ALL: [Arm; 2] = [Arm::Left, Arm::Right];

    #[must_use]
    pub fn limb(self) -> Limb {
        match self {
            Arm::Left => Limb::LeftArm,
            Arm::Right => Limb::RightArm,
        }
    }
}

/// An arm whose skin drags cloth along: `grip` runs from 0 (cloth slides off) to 1 (cloth sticks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub arm: Arm,
    pub grip: f32,
}

/// Which stretch of a fastener is closed, as shares of its length. Fasteners without one are
/// closed from end to end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closing {
    /// Its place in the fasteners of the cloth asset.
    pub fastener: usize,
    pub from: f32,
    pub to: f32,
}

impl Closing {
    #[must_use]
    pub fn open(fastener: usize) -> Closing {
        Closing {
            fastener,
            from: 1.0,
            to: 0.0,
        }
    }

    #[must_use]
    pub fn closed(fastener: usize) -> Closing {
        Closing {
            fastener,
            from: 0.0,
            to: 1.0,
        }
    }

    #[must_use]
    pub fn holds(&self, at: f32) -> bool {
        self.from < self.to && (self.from..=self.to).contains(&at)
    }
}

/// How firmly a piece's seams follow the wearer: 1 is sewn on, 0 leaves the piece a free garment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fastening {
    pub piece: PieceKey,
    pub hold: f32,
}
