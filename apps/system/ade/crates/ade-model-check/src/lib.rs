//! Looks for everything that is wrong with a model: broken surfaces, clothes that sink into
//! what they cover, weights that tear, and expectations that are not met.

mod finding;
mod layering;
mod surface;

use std::collections::BTreeSet;

use ade_model_figure::{Rehearsal, posed};
use layering::Stand;
use rikka_physics_trial::Act;
use rikka_rk3d::{Document, Key, PartRef, Pose};

pub use finding::{Finding, Kind, Level};

const SAMPLES: usize = 12;

const PARALLEL: rikka_parallel::Parallel = rikka_parallel::Parallel::new().grain(1);

/// What to look at. Everything when nothing is named.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub parts: Option<BTreeSet<PartRef>>,
    pub outfits: Option<BTreeSet<Key>>,
    pub poses: Option<BTreeSet<Key>>,
    /// Lets the figure walk, turn, jump and crouch, and looks where swinging parts go meanwhile.
    pub moving: bool,
}

impl Asked {
    fn wants(&self, part: &PartRef) -> bool {
        self.parts.as_ref().is_none_or(|parts| parts.contains(part))
    }
}

fn swung(rehearsal: &Rehearsal, act: Act) -> Result<Vec<Pose>, String> {
    let poses = rehearsal.poses(act, SAMPLES);
    poses.map_err(|error| error.to_string())
}

fn rehearsal(document: &Document, outfit: Option<&Key>) -> Result<Option<Rehearsal>, String> {
    let rehearsal = Rehearsal::of(document, outfit).map_err(|error| error.to_string())?;
    let swings = rehearsal.swings().map_err(|error| error.to_string())?;
    Ok(swings.then_some(rehearsal))
}

/// Checks a document, the worst findings first.
#[must_use]
pub fn check(document: &Document, asked: &Asked) -> Vec<Finding> {
    let mut findings: Vec<Finding> = document
        .validate()
        .iter()
        .flat_map(|(_, problems)| &problems.places)
        .map(|place| Finding::new(Kind::Contradiction, &place.document, place.to_string()))
        .collect();
    let parts: Vec<(PartRef, &rikka_rk3d::Part)> = document
        .parts()
        .filter(|(place, _)| asked.wants(place))
        .collect();
    let has_bones = ade_model_figure::Bones::of(document)
        .iter()
        .next()
        .is_some();
    let found = PARALLEL.map(&parts, |(place, part)| {
        surface::faults(place, part, has_bones)
    });
    findings.extend(found.into_iter().flatten());
    let outfits: Vec<Option<Key>> = match (&asked.outfits, document.outfits.is_empty()) {
        (Some(outfits), _) => outfits.iter().cloned().map(Some).collect(),
        (None, true) => vec![None],
        (None, false) => document.outfits.keys().cloned().map(Some).collect(),
    };
    for outfit in &outfits {
        let outfit = outfit.as_ref();
        let resolved = document.resolve(outfit);
        let standing = layering::layers(document, outfit);
        let (resolved, resting) = match (resolved, standing) {
            (Ok(resolved), Ok(resting)) => (resolved, resting),
            (Err(error), _) | (_, Err(error)) => {
                let what = error.to_string();
                findings.push(Finding::new(Kind::Contradiction, "outfit", what));
                continue;
            }
        };
        findings.extend(resolved.notices.iter().map(|notice| {
            let place = outfit.map_or("body", Key::as_str);
            Finding::new(Kind::WithoutEffect, place, notice.to_string())
        }));
        let contacts = |layers: &[layering::Layer], stand: Stand<'_>| {
            layering::contacts(document, &resting, layers, &resolved.overlaps, stand)
        };
        let stood = |pose: &Pose, stand: Stand<'_>| {
            let layers =
                posed(document, outfit, pose).and_then(|posed| layering::layers(&posed, outfit));
            match layers {
                Ok(layers) => contacts(&layers, stand),
                Err(error) => vec![stand.refused(error.to_string())],
            }
        };
        let poses = document
            .poses
            .iter()
            .filter(|(key, pose)| match &asked.poses {
                Some(poses) => poses.contains(*key),
                None => pose.check,
            });
        let stands: Vec<Option<(&Key, &Pose)>> =
            std::iter::once(None).chain(poses.map(Some)).collect();
        let found = PARALLEL.map(&stands, |stand| {
            let Some((key, pose)) = stand else {
                return contacts(&resting, Stand::Rest);
            };
            stood(pose, Stand::Posed(key))
        });
        let mut found: Vec<Finding> = found.into_iter().flatten().collect();
        if asked.moving {
            let rehearsal = rehearsal(document, outfit);
            let moving = PARALLEL.map(&Act::ALL, |act| {
                let stand = Stand::Moving(act.name());
                let poses = match &rehearsal {
                    Ok(Some(rehearsal)) => swung(rehearsal, *act),
                    Ok(None) => return Vec::new(),
                    Err(reason) => Err(reason.clone()),
                };
                match poses {
                    Ok(poses) => poses.iter().flat_map(|pose| stood(pose, stand)).collect(),
                    Err(reason) => vec![stand.refused(reason)],
                }
            });
            found.extend(moving.into_iter().flatten());
        }
        findings.extend(finding::worst_poses(found).into_iter().filter(|finding| {
            finding
                .place
                .parse()
                .map_or(true, |place| asked.wants(&place))
        }));
    }
    findings.sort_by(|a, b| {
        a.level()
            .cmp(&b.level())
            .then(b.amount.total_cmp(&a.amount))
            .then_with(|| a.place.cmp(&b.place))
    });
    findings
}
