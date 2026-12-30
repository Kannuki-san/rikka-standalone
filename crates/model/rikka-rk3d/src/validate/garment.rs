use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use rikka_model_core::FabricMeasure;

use crate::document::{Closure, Fabric, Garment, Holding, NaturalShape, Part, Pose};
use crate::key::Key;

const MOST_PRESSURE: f32 = 1e6;
const MOST_FORCE: f32 = 1e5;
const LARGEST_PATTERN: f32 = 100.0;
const WIDEST_GAP: f32 = 1.0;
const SHORTEST_ELASTIC: f32 = 0.05;

pub(super) type Faults = Vec<(String, String)>;

pub(super) fn faults(garment: &Garment, part: &Part, poses: &BTreeMap<Key, Pose>) -> Faults {
    let mut check = Check { faults: Vec::new() };
    check.fabric("fabric", &garment.fabric);
    for (region, fabric) in &garment.fabrics {
        check.fabric(&region.to_string(), fabric);
    }
    match &garment.natural {
        NaturalShape::Modelled => {}
        NaturalShape::Posed { pose } => {
            if !poses.contains_key(pose) {
                check.fail("natural", format!("pose \"{pose}\" does not exist"));
            }
        }
        NaturalShape::Pattern { uv_map, size } => {
            if part.mesh.uv_map(uv_map.as_str()).is_none() {
                check.fail("natural", format!("UV map \"{uv_map}\" does not exist"));
            }
            check.within(
                "natural",
                "size",
                *size,
                f32::MIN_POSITIVE..=LARGEST_PATTERN,
            );
        }
    }
    for hold in &garment.holds {
        if let Holding::Clinging { pressure, peel } = hold.how {
            check.within(&hold.key, "pressure", pressure, 0.0..=MOST_PRESSURE);
            check.within(&hold.key, "peel", peel, 0.0..=MOST_PRESSURE);
        }
    }
    for elastic in &garment.elastics {
        let key = &elastic.key;
        check.within(key, "relaxed", elastic.relaxed, SHORTEST_ELASTIC..=1.0);
        check.within(key, "tension", elastic.tension, 0.0..=MOST_FORCE);
    }
    for opening in &garment.openings {
        if opening.edges[0] == opening.edges[1] {
            check.fail(&opening.key, "both edges are the same path".to_owned());
        }
    }
    for fastener in &garment.fasteners {
        let key = &fastener.key;
        if let Some(strength) = fastener.strength {
            check.within(key, "strength", strength, 0.0..=MOST_FORCE);
        }
        for point in fastener.closure.points() {
            check.within(key, "at", point.at, 0.0..=1.0);
        }
        check.closure(key, &fastener.closure, garment);
    }
    check.faults
}

struct Check {
    faults: Faults,
}

impl Check {
    fn fail(&mut self, element: impl ToString, reason: String) {
        self.faults.push((element.to_string(), reason));
    }

    fn within(
        &mut self,
        element: impl ToString,
        name: &str,
        value: f32,
        range: RangeInclusive<f32>,
    ) {
        if !range.contains(&value) {
            let (least, most) = range.into_inner();
            self.fail(element, format!("`{name}` leaves {least} to {most}"));
        }
    }

    fn fabric(&mut self, element: &str, fabric: &Fabric) {
        for measure in FabricMeasure::ALL {
            self.within(element, measure.name(), measure.of(fabric), measure.range());
        }
    }

    fn closure(&mut self, key: &Key, closure: &Closure, garment: &Garment) {
        match closure {
            Closure::Zipper { opening, .. } => {
                if garment.opening(opening).is_none() {
                    self.fail(key, format!("opening \"{opening}\" does not exist"));
                }
            }
            Closure::Buckle { holes, hole, .. } => {
                let is_sound = holes.iter().all(|at| (0.0..=1.0).contains(at))
                    && holes.is_sorted_by(|one, other| one < other)
                    && (*hole as usize) < holes.len();
                if !is_sound {
                    let reason = "needs rising holes from 0 to 1, one of them used";
                    self.fail(key, reason.to_owned());
                }
            }
            Closure::Lacing { eyelets, gap } => {
                if eyelets.is_empty() {
                    self.fail(key, "has no eyelets".to_owned());
                }
                self.within(key, "gap", *gap, 0.0..=WIDEST_GAP);
            }
            Closure::Tape { sides } if sides[0] == sides[1] => {
                self.fail(key, "both sides are the same region".to_owned());
            }
            Closure::Button { .. }
            | Closure::Snap { .. }
            | Closure::Hook { .. }
            | Closure::Tape { .. }
            | Closure::Tie { .. } => {}
        }
    }
}
