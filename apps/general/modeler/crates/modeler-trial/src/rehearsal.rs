use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_model_core::{Model, NodeId};
use rikka_rk3d::{BoneTransform, Document, ElementRef, Key, Pose};
use rikka_rk3d_convert::{Purpose, to_model_with_bones};

use crate::act::Act;
use crate::trial::{Hands, RATE, Trial};
use crate::{Told, words};

const SAMPLES: usize = 12;

/// A figure in one outfit that goes through acts to be looked at pose by pose.
#[derive(Debug)]
pub struct Rehearsal {
    model: Arc<Model>,
    bones: BTreeMap<ElementRef, NodeId>,
}

impl Rehearsal {
    pub fn of(document: &Document, outfit: Option<&Key>) -> Told<Rehearsal> {
        let (model, bones) = to_model_with_bones(document, outfit, Purpose::View).map_err(words)?;
        Ok(Rehearsal {
            model: Arc::new(model),
            bones,
        })
    }

    /// Lets the figure act once to get going and once to be looked at. Nothing when nothing
    /// swings.
    pub fn poses(&self, act: Act) -> Told<Vec<Pose>> {
        let mut trial = Trial::new(Arc::clone(&self.model))?;
        if !trial.swings() {
            return Ok(Vec::new());
        }
        trial.begin(act);
        let round = (act.seconds() * RATE) as usize;
        let hands = Hands::default();
        for _ in 0..round {
            trial.step(&hands)?;
        }
        let mut poses = Vec::with_capacity(SAMPLES);
        let apart = (round / SAMPLES).max(1);
        for tick in 1..=round {
            trial.step(&hands)?;
            if tick % apart == 0 {
                poses.push(self.pose(&trial, act));
            }
        }
        Ok(poses)
    }

    fn pose(&self, trial: &Trial, act: Act) -> Pose {
        let bones = self.bones.iter().map(|(bone, node)| {
            let (scale, rotation, translation) = trial.local(*node).to_scale_rotation_translation();
            let transform = BoneTransform {
                translation,
                rotation: rotation.normalize(),
                scale,
            };
            (bone.clone(), transform)
        });
        Pose {
            bones: bones.collect(),
            name: act.name().to_owned(),
            ..Pose::default()
        }
    }
}
