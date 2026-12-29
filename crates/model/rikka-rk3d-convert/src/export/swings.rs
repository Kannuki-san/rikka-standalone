use glam::Vec3;
use rikka_model_core::{ColliderShape, Strand, Swing, SwingCollider, Swings};
use rikka_rk3d::{ElementRef, PartDefinition, PartRef, Scope};
use rustc_hash::FxHashMap;

use super::vrm::find_collider;
use super::{Purpose, Scene};

const SHORTEST: f32 = 1.0e-3;

/// Bones of a strand in the rig, with where the last one ends.
pub(super) struct Traced {
    pub(super) bones: Vec<(ElementRef, usize)>,
    pub(super) tail: Option<Vec3>,
    /// The lengths of the bones that swing.
    pub(super) lengths: Vec<f32>,
}

impl Traced {
    pub(super) fn swinging(&self) -> &[(ElementRef, usize)] {
        &self.bones[..self.lengths.len()]
    }
}

/// Whether MMD's own rigid bodies are all that moves a part.
fn moves_by_bodies(definition: &PartDefinition) -> bool {
    let bodies = definition.targets.mmd.as_ref();
    definition.swings.is_empty() && bodies.is_some_and(|mmd| !mmd.joints.is_empty())
}

impl Scene<'_> {
    /// Tells programs of our own how the parts swing, without any detour over another format.
    pub(super) fn add_swings(&mut self) {
        let document = self.document;
        let places: Vec<PartRef> = self.resolved.parts.keys().cloned().collect();
        let parts = || {
            places
                .iter()
                .filter_map(|place| Some((place, &document.part(place)?.definition)))
        };
        if self.purpose != Purpose::View || parts().any(|(_, held)| moves_by_bodies(held)) {
            return;
        }
        let mut swings = Swings::default();
        let mut placed: FxHashMap<ElementRef, usize> = FxHashMap::default();
        for (place, definition) in parts() {
            let home = Scope::Part(place.clone());
            for swing in &definition.swings {
                let strands: Vec<Strand> = self
                    .trace(&home, swing)
                    .into_iter()
                    .map(|traced| Strand {
                        nodes: traced.bones.iter().map(|(_, at)| self.bones[*at]).collect(),
                        tail: traced.tail,
                    })
                    .collect();
                let mut colliders = Vec::new();
                for collider in &swing.colliders {
                    let collider = collider.resolved(&home);
                    let known = placed.get(&collider).copied();
                    let index = known.or_else(|| {
                        swings.colliders.push(self.swing_collider(&collider)?);
                        Some(swings.colliders.len() - 1)
                    });
                    if let Some(index) = index {
                        placed.insert(collider, index);
                        colliders.push(index);
                    }
                }
                if !strands.is_empty() {
                    swings.swings.push(Swing {
                        name: place.element(swing.key.clone()).to_string(),
                        strands,
                        weave: swing.weave,
                        radius: swing.radius.clone(),
                        feel: swing.feel.clone(),
                        limit: swing.limit.clone(),
                        colliders,
                        meets_swings: swing.meets_swings,
                    });
                }
            }
        }
        if !swings.is_empty() {
            self.builder.extend_with(swings);
        }
    }

    fn swing_collider(&self, collider: &ElementRef) -> Option<SwingCollider> {
        let (scope, held) = find_collider(self.document, collider)?;
        let bone = held.bone.resolved(&scope);
        let turn = self.axes_of(&bone);
        Some(SwingCollider {
            node: self.bone(&bone)?,
            shape: match held.shape {
                ColliderShape::Sphere { center, radius } => ColliderShape::Sphere {
                    center: turn * center,
                    radius,
                },
                ColliderShape::Capsule { start, end, radius } => ColliderShape::Capsule {
                    start: turn * start,
                    end: turn * end,
                    radius,
                },
                ColliderShape::Plane { center, normal } => ColliderShape::Plane {
                    center: turn * center,
                    normal: turn * normal,
                },
            },
            inside: held.inside,
        })
    }

    /// The strands of a swing as far as their bones are worn and at least one of them swings.
    pub(super) fn trace(&self, home: &Scope, swing: &rikka_rk3d::Swing) -> Vec<Traced> {
        let strands = swing.strands.iter().filter_map(|strand| {
            let bones: Vec<(ElementRef, usize)> = strand
                .iter()
                .filter_map(|bone| {
                    let place = bone.resolved(home);
                    let at = self.rig.index(&place)?;
                    Some((place, at))
                })
                .collect();
            let last = bones.last()?.1;
            let tail = self.rig.bone(last).tail;
            let tail = tail.filter(|tail| tail.length() > SHORTEST);
            let steps = bones.windows(2).map(|pair| {
                let (one, other) = (pair[0].1, pair[1].1);
                self.rig.position(one).distance(self.rig.position(other))
            });
            let lengths: Vec<f32> = steps.chain(tail.map(Vec3::length)).collect();
            (!lengths.is_empty()).then(|| Traced {
                tail: tail.map(|tail| self.rig.axes(last) * tail),
                bones,
                lengths,
            })
        });
        strands.collect()
    }
}
