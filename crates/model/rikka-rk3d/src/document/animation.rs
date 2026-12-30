use serde::{Deserialize, Serialize};

use crate::array::Array;
use crate::key::Key;
use crate::reference::{ElementRef, PartRef, Scope};

/// A short motion that belongs to the model, such as a lid that opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animation {
    pub name: String,
    pub looping: bool,
    /// Each moves something else.
    pub channels: Vec<AnimationChannel>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationChannel {
    pub key: Key,
    pub target: AnimationTarget,
    pub interpolation: KeyInterpolation,
    pub frames: Frames,
}

/// The moments of a channel and what it holds at each of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frames {
    /// Seconds, rising.
    pub times: Array<f32>,
    /// The values of every moment in turn; cubic ones hold the incoming tangent, the value and
    /// the outgoing tangent.
    pub values: Array<f32>,
}

impl Frames {
    #[must_use]
    pub fn new(times: impl Into<Array<f32>>, values: impl Into<Array<f32>>) -> Frames {
        Frames {
            times: times.into(),
            values: values.into(),
        }
    }

    /// Whether the times rise and every moment has the finite values a channel needs.
    #[must_use]
    pub fn fit(&self, target: &AnimationTarget, interpolation: KeyInterpolation) -> bool {
        !self.times.is_empty()
            && self.times.is_sorted_by(|one, other| one < other)
            && self.values.len() == self.times.len() * interpolation.numbers_per_frame(target)
            && self
                .times
                .iter()
                .chain(self.values.iter())
                .all(|number| number.is_finite())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyInterpolation {
    Step,
    #[default]
    Linear,
    Cubic,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum AnimationTarget {
    Translation { bone: ElementRef },
    Rotation { bone: ElementRef },
    Scale { bone: ElementRef },
    Morph { morph: ElementRef },
    Expression { expression: Key },
    Visibility { part: PartRef },
    Number { name: String },
}

impl KeyInterpolation {
    /// How many numbers belong to every moment of a target.
    #[must_use]
    pub fn numbers_per_frame(self, target: &AnimationTarget) -> usize {
        let blocks = match self {
            Self::Cubic => 3,
            Self::Step | Self::Linear => 1,
        };
        blocks * target.width()
    }
}

impl AnimationTarget {
    /// How many numbers one value has.
    #[must_use]
    pub fn width(&self) -> usize {
        match self {
            Self::Translation { .. } | Self::Scale { .. } => 3,
            Self::Rotation { .. } => 4,
            Self::Morph { .. }
            | Self::Expression { .. }
            | Self::Visibility { .. }
            | Self::Number { .. } => 1,
        }
    }

    /// The same target with its element named in full.
    #[must_use]
    pub fn resolved(&self, home: &Scope) -> AnimationTarget {
        let mut target = self.clone();
        match &mut target {
            Self::Translation { bone: element }
            | Self::Rotation { bone: element }
            | Self::Scale { bone: element }
            | Self::Morph { morph: element } => *element = element.resolved(home),
            Self::Expression { .. } | Self::Visibility { .. } | Self::Number { .. } => {}
        }
        target
    }
}
