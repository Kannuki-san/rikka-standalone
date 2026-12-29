use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_model_core::{Model, NodeId};
use rikka_physics_trial::{Act, Hands, Trial};
use rikka_rk3d::{BoneTransform, Document, ElementRef, Key, Pose};
use rikka_rk3d_convert::{Purpose, to_model_with_bones};

/// A figure in one outfit that goes through acts to be looked at pose by pose.
#[derive(Clone, Debug)]
pub struct Rehearsal {
    model: Arc<Model>,
    bones: Arc<BTreeMap<ElementRef, NodeId>>,
}

impl Rehearsal {
    pub fn of(document: &Document, outfit: Option<&Key>) -> rikka_rk3d_convert::Result<Rehearsal> {
        let (model, bones) = to_model_with_bones(document, outfit, Purpose::View)?;
        Ok(Rehearsal {
            model: Arc::new(model),
            bones: Arc::new(bones),
        })
    }

    #[must_use]
    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }

    /// The figure at rest, ready to act.
    pub fn trial(&self) -> rikka_physics_trial::Result<Trial> {
        Trial::new(Arc::clone(&self.model))
    }

    /// Whether anything of the figure swings.
    pub fn swings(&self) -> rikka_physics_trial::Result<bool> {
        self.trial().map(|trial| trial.swings())
    }

    /// Lets the figure act once to get going and once to be seen, `count` times evenly.
    pub fn moments(
        &self,
        act: Act,
        count: usize,
        mut see: impl FnMut(&Trial),
    ) -> rikka_physics_trial::Result<()> {
        let mut trial = self.trial()?;
        trial.begin(act);
        let round = (act.seconds() * Trial::RATE) as usize;
        let hands = Hands::default();
        for _ in 0..round {
            trial.step(&hands)?;
        }
        let mut seen = 0;
        for tick in 1..=round {
            trial.step(&hands)?;
            if tick * count / round > seen {
                seen += 1;
                see(&trial);
            }
        }
        Ok(())
    }

    /// How the figure stands at the [`Rehearsal::moments`] of an act.
    pub fn poses(&self, act: Act, count: usize) -> rikka_physics_trial::Result<Vec<Pose>> {
        let mut poses = Vec::with_capacity(count);
        self.moments(act, count, |trial| poses.push(self.pose(trial, act)))?;
        Ok(poses)
    }

    /// How the bones of the document stand in a trial of this rehearsal.
    #[must_use]
    pub fn pose(&self, trial: &Trial, act: Act) -> Pose {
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
