use glam::Vec3;
use serde::{Deserialize, Serialize};

/// How the figure looks at something.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gaze {
    pub by: GazeBy,
    /// Where the figure sees from, in the space of the head.
    pub from: Vec3,
    pub inward: GazeRange,
    pub outward: GazeRange,
    pub down: GazeRange,
    pub up: GazeRange,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GazeBy {
    /// The eyes turn.
    #[default]
    Bones,
    /// The expressions that look to a side show.
    Expressions,
}

/// The eyes reach `reach` once the target is `angle` degrees to a side. The reach counts in
/// degrees for bones and as a weight for expressions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GazeRange {
    pub angle: f32,
    pub reach: f32,
}
