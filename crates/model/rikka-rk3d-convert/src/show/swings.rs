use rikka_model_core::{ColliderShape, Strand, Swing, SwingCollider, Swings};
use rikka_rk3d::{Collider, Document, ElementRef, Owner, PartRef, Scope};
use rustc_hash::FxHashMap;

use super::Scene;

const SHORTEST: f32 = 1.0e-3;

fn find_collider<'d>(document: &'d Document, place: &ElementRef) -> Option<(Scope, &'d Collider)> {
    let held = match &place.scope {
        Scope::Owner(Owner::Body) => &document.body.skeleton.colliders,
        Scope::Part(part) => &document.part(part)?.definition.colliders,
        _ => return None,
    };
    let collider = held.iter().find(|collider| collider.key == place.key)?;
    Some((place.scope.clone(), collider))
}

impl Scene<'_> {
    pub(super) fn add_swings(&mut self) {
        let document = self.document;
        let places: Vec<PartRef> = self.resolved.parts.keys().cloned().collect();
        let parts = || {
            places
                .iter()
                .filter_map(|place| Some((place, &document.part(place)?.definition)))
        };
        let mut swings = Swings::default();
        let mut placed: FxHashMap<ElementRef, usize> = FxHashMap::default();
        for (place, definition) in parts() {
            let home = Scope::Part(place.clone());
            for swing in &definition.swings {
                let strands = self.strands(&home, swing);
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
        let turn = self.rig.axes(self.rig.index(&bone)?);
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

    fn strands(&self, home: &Scope, swing: &rikka_rk3d::Swing) -> Vec<Strand> {
        let strands = swing.strands.iter().filter_map(|strand| {
            let bones: Vec<usize> = strand
                .iter()
                .filter_map(|bone| self.rig.index(&bone.resolved(home)))
                .collect();
            let &last = bones.last()?;
            let tail = self.rig.bone(last).tail;
            let tail = tail.filter(|tail| tail.length() > SHORTEST);
            (bones.len() > 1 || tail.is_some()).then(|| Strand {
                nodes: bones.iter().map(|&at| self.bones[at]).collect(),
                tail: tail.map(|tail| self.rig.axes(last) * tail),
            })
        });
        strands.collect()
    }
}
