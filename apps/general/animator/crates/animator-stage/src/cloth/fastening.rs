use animator_cast::FigureId;
use animator_hold::closing;
use animator_wardrobe::Closed;
use rikka_physics_tailor::{ClothAsset, Handling};

use crate::Stage;

#[derive(Clone, Debug, PartialEq)]
pub struct FastenerDraft {
    pub figure: FigureId,
    pub fastener: String,
    pub closed: Closed,
}

impl FastenerDraft {
    pub(crate) fn apply(&self, asset: &ClothAsset, handling: &mut Handling) {
        let mut fasteners = asset.fasteners.iter();
        let Some(fastener) = fasteners.position(|held| held.name == self.fastener) else {
            return;
        };
        handling
            .closings
            .retain(|closing| closing.fastener != fastener);
        handling.closings.extend(closing(fastener, self.closed));
    }
}

impl Stage {
    pub fn draft_fastener(&mut self, draft: Option<FastenerDraft>) {
        if self.scene.fastening != draft {
            self.change().fastening = draft;
            self.watchers.repaint();
        }
    }

    pub fn fastener_draft(&self) -> Option<&FastenerDraft> {
        self.scene.fastening.as_ref()
    }
}
