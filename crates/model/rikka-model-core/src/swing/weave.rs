use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// How the strands of a swing hold on to each other sideways.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Weave {
    /// Every strand swings by itself, as hair does.
    #[default]
    Loose,
    /// Neighbours are joined, as in a cape.
    Open,
    /// The last strand is joined to the first as well, as in a skirt.
    Loop,
}

impl Weave {
    /// The strand before and the strand after one of `count`.
    #[must_use]
    pub fn beside(self, strand: usize, count: usize) -> [Option<usize>; 2] {
        let last = count.saturating_sub(1);
        match self {
            Self::Loose => [None, None],
            Self::Open => [strand.checked_sub(1), (strand < last).then_some(strand + 1)],
            Self::Loop if count < 3 => Self::Open.beside(strand, count),
            Self::Loop => [
                Some(strand.checked_sub(1).unwrap_or(last)),
                Some(if strand < last { strand + 1 } else { 0 }),
            ],
        }
    }
}

/// The board that fills the gaps between a bone and the strands beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    /// Lays +X across the strands and +Y along the bone.
    pub turn: Quat,
    pub width: f32,
}

impl Weave {
    /// The panel of a bone of one strand of `count`, which points along the unit vector `axis`.
    /// `middle` tells where the middle of the bone at the same level of a strand is.
    #[must_use]
    pub fn panel(
        self,
        strand: usize,
        count: usize,
        axis: Vec3,
        middle: impl Fn(usize) -> Option<Vec3>,
    ) -> Option<Panel> {
        let own = middle(strand)?;
        let beside = self.beside(strand, count);
        let [before, after] = beside.map(|strand| strand.and_then(&middle));
        let gaps = [before, after].into_iter().flatten();
        let width = gaps.map(|other| other.distance(own) * 0.5).sum();
        let across = after.unwrap_or(own) - before.unwrap_or(own);
        let side = across.reject_from_normalized(axis).try_normalize()?;
        Some(Panel {
            turn: Quat::from_mat3(&Mat3::from_cols(side, axis, side.cross(axis))),
            width,
        })
    }
}
