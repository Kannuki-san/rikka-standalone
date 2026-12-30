use rikka_model_core::{Feel, Profile, SwingLimit, Weave};
use serde::{Deserialize, Serialize};

use crate::key::Key;
use crate::reference::ElementRef;

/// Strands of bones that swing with one feel: a head of hair, a tail, an ear. Clothes are
/// cloth instead; see [`Garment`](super::Garment).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Swing {
    pub key: Key,
    pub name: String,
    /// Each strand lists its bones from the root to the tip. Its last bone swings if it has a
    /// tail and otherwise only marks where the one before it ends. Neighbours in the list are
    /// neighbours in the weave.
    pub strands: Vec<Vec<ElementRef>>,
    #[serde(default, skip_serializing_if = "is_loose")]
    pub weave: Weave,
    /// In metres.
    pub radius: Profile,
    pub feel: Feel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SwingLimit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<ElementRef>,
    /// Bounces off other swings that do so too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meets_swings: bool,
}

fn is_loose(weave: &Weave) -> bool {
    *weave == Weave::Loose
}

impl Swing {
    /// The thickest a bone may be, in metres.
    pub const MOST_RADIUS: f32 = 1.0;

    #[must_use]
    pub fn new(key: Key, strands: Vec<Vec<ElementRef>>, feel: Feel) -> Swing {
        Swing {
            name: key.to_string(),
            key,
            strands,
            weave: Weave::Loose,
            radius: Profile::from(0.02),
            feel,
            limit: None,
            colliders: Vec::new(),
            meets_swings: false,
        }
    }

    /// Every bone of every strand.
    pub fn bones(&self) -> impl Iterator<Item = &ElementRef> {
        self.strands.iter().flatten()
    }
}
