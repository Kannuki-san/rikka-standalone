use std::sync::Arc;

use modeler_check::{Asked, Finding, check};
use modeler_trial::{Act, Hands, Wind};
use rikka_app::prelude::*;
use rikka_model::rk3d::Purpose;
use rikka_rk3d::{Key as Name, PartRef, Profile, Swing, SwingLimit, SwingRange};
use serde_json::{Value, json};

use crate::modeler::Modeler;
use crate::scene::Swaying;
use crate::workspace::Workspace;

const CHECKING: &str = "modeler.swings.checking";
const TURBULENCE: f32 = 0.4;
const OPEN: f32 = 180.0;

/// A number of a swing that someone can turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Dial {
    Hertz,
    Damping,
    Support,
    Carried,
    Gravity,
    Air,
    Wind,
    Mass,
    Stretch,
    Squish,
    Radius,
    Limit,
}

/// The place along a strand a value is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum End {
    Whole,
    Root,
    Tip,
}

impl Dial {
    /// What decides most of how a swing feels.
    pub(crate) const FIRST: [Dial; 6] = [
        Dial::Hertz,
        Dial::Damping,
        Dial::Support,
        Dial::Carried,
        Dial::Radius,
        Dial::Limit,
    ];
    pub(crate) const MORE: [Dial; 6] = [
        Dial::Gravity,
        Dial::Air,
        Dial::Wind,
        Dial::Mass,
        Dial::Stretch,
        Dial::Squish,
    ];

    /// The field of the step that sets it, which is its name in the catalogs too.
    pub(crate) fn field(self) -> &'static str {
        match self {
            Dial::Hertz => "hertz",
            Dial::Damping => "damping",
            Dial::Support => "support",
            Dial::Carried => "carried",
            Dial::Gravity => "gravity",
            Dial::Air => "air",
            Dial::Wind => "wind",
            Dial::Mass => "mass",
            Dial::Stretch => "stretch",
            Dial::Squish => "squish",
            Dial::Radius => "radius",
            Dial::Limit => "limit",
        }
    }

    pub(crate) fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Dial::Hertz => 0.2..=8.0,
            Dial::Damping => 0.0..=1.5,
            Dial::Support | Dial::Carried | Dial::Squish => 0.0..=1.0,
            Dial::Gravity | Dial::Wind | Dial::Mass => 0.0..=2.0,
            Dial::Air => 0.0..=20.0,
            Dial::Stretch => 0.0..=1.0,
            Dial::Radius => 0.0..=0.1,
            Dial::Limit => 0.0..=OPEN,
        }
    }

    pub(crate) fn shown(self, value: f32) -> String {
        match self {
            Dial::Hertz => format!("{value:.1} Hz"),
            Dial::Radius => format!("{:.1} cm", value * 100.0),
            Dial::Limit if value >= OPEN => "—".to_owned(),
            Dial::Limit => format!("{value:.0}°"),
            Dial::Mass => format!("{value:.2} kg/m"),
            Dial::Air => format!("{value:.1}"),
            _ => format!("{:.0} %", value * 100.0),
        }
    }

    fn profile(self, swing: &Swing) -> Profile {
        let feel = &swing.feel;
        match self {
            Dial::Hertz => feel.hertz.clone(),
            Dial::Damping => feel.damping.clone(),
            Dial::Support => feel.support.clone(),
            Dial::Carried => feel.carried.clone(),
            Dial::Gravity => feel.gravity.clone(),
            Dial::Air => feel.air.clone(),
            Dial::Wind => feel.wind.clone(),
            Dial::Mass => feel.mass.clone(),
            Dial::Stretch => feel.stretch.clone(),
            Dial::Squish => feel.squish.clone(),
            Dial::Radius => swing.radius.clone(),
            Dial::Limit => match swing.limit.as_ref().map(|limit| &limit.range) {
                None => Profile::from(OPEN),
                Some(
                    SwingRange::Cone { angle }
                    | SwingRange::Hinge { angle }
                    | SwingRange::Spherical { pitch: angle, .. },
                ) => degrees(angle),
            },
        }
    }

    pub(crate) fn value(self, swing: &Swing, end: End) -> f32 {
        let profile = self.profile(swing);
        match end {
            End::Whole => profile.value,
            End::Root => profile.at(0.0),
            End::Tip => profile.at(1.0),
        }
    }

    fn set(self, swing: &mut Swing, end: End, value: f32) {
        let before = self.profile(swing);
        let after = match end {
            End::Whole => Profile { value, ..before },
            End::Root => Profile::between(value, before.at(1.0)),
            End::Tip => Profile::between(before.at(0.0), value),
        };
        let feel = &mut swing.feel;
        let held = match self {
            Dial::Hertz => &mut feel.hertz,
            Dial::Damping => &mut feel.damping,
            Dial::Support => &mut feel.support,
            Dial::Carried => &mut feel.carried,
            Dial::Gravity => &mut feel.gravity,
            Dial::Air => &mut feel.air,
            Dial::Wind => &mut feel.wind,
            Dial::Mass => &mut feel.mass,
            Dial::Stretch => &mut feel.stretch,
            Dial::Squish => &mut feel.squish,
            Dial::Radius => &mut swing.radius,
            Dial::Limit => {
                swing.limit = match after.value >= OPEN {
                    true => None,
                    false => Some(opened(swing.limit.take(), &after)),
                };
                return;
            }
        };
        *held = after;
    }

    /// The value as the step that sets it wants it.
    fn told(self, swing: &Swing) -> Value {
        let value = along(&self.profile(swing));
        let limit = swing.limit.as_ref().filter(|_| self == Dial::Limit);
        match limit.map(|limit| &limit.range) {
            None | Some(SwingRange::Cone { .. }) => value,
            Some(SwingRange::Hinge { .. }) => json!({ "hinge": value }),
            Some(SwingRange::Spherical { yaw, .. }) => {
                json!({ "pitch": value, "yaw": along(&degrees(yaw)) })
            }
        }
    }
}

fn degrees(angle: &Profile) -> Profile {
    Profile {
        value: angle.value.to_degrees(),
        keys: angle.keys.clone(),
    }
}

/// A value, or a list of them from the root to the tip, as steps read them.
fn along(profile: &Profile) -> Value {
    match profile.keys.len().max(2) - 1 {
        _ if profile.keys.is_empty() => json!(profile.value),
        last => (0..=last)
            .map(|step| profile.at(step as f32 / last as f32))
            .collect(),
    }
}

/// The limit with its first angle changed, or a cone where there was none.
fn opened(limit: Option<SwingLimit>, degrees: &Profile) -> SwingLimit {
    let widest = Profile {
        value: degrees.value.to_radians(),
        keys: degrees.keys.clone(),
    };
    let Some(limit) = limit else {
        return SwingLimit::cone(widest);
    };
    let range = match limit.range {
        SwingRange::Cone { .. } => SwingRange::Cone { angle: widest },
        SwingRange::Hinge { .. } => SwingRange::Hinge { angle: widest },
        SwingRange::Spherical { yaw, .. } => SwingRange::Spherical { pitch: widest, yaw },
    };
    SwingLimit { range, ..limit }
}

/// A swing by the part it belongs to.
pub(crate) type SwingPlace = (PartRef, Name);

/// Everything the person has set to try swings out.
#[derive(Clone, Debug)]
pub(crate) struct SwingDesk {
    pub(crate) act: Act,
    pub(crate) is_playing: bool,
    pub(crate) wind: f32,
    pub(crate) purpose: Purpose,
    pub(crate) shows_guides: bool,
    /// Chooses values for the root and the tip apart.
    pub(crate) is_parted: bool,
    pub(crate) shows_more: bool,
    chosen: Option<SwingPlace>,
    /// The chosen swing with values that are still being turned.
    draft: Option<Swing>,
    pub(crate) is_checking: bool,
    pub(crate) findings: Option<Vec<Finding>>,
}

impl Default for SwingDesk {
    fn default() -> SwingDesk {
        SwingDesk {
            act: Act::Walk,
            is_playing: true,
            wind: 0.0,
            purpose: Purpose::View,
            shows_guides: true,
            is_parted: false,
            shows_more: false,
            chosen: None,
            draft: None,
            is_checking: false,
            findings: None,
        }
    }
}

impl Modeler {
    pub(crate) fn sways(&self) -> bool {
        self.workspace == Workspace::Swings
    }

    /// Every swing of the model.
    pub(crate) fn swings(&self) -> Vec<(SwingPlace, &Swing)> {
        let parts = self.document().into_iter().flat_map(|held| held.parts());
        parts
            .flat_map(|(place, part)| {
                let swings = part.definition.swings.iter();
                swings.map(move |swing| ((place.clone(), swing.key.clone()), swing))
            })
            .collect()
    }

    /// The swing the values belong to, with those that are being turned right now.
    pub(crate) fn chosen_swing(&self) -> Option<(SwingPlace, Swing)> {
        let swings = self.swings();
        let chosen = self.swing.chosen.as_ref();
        let held = swings
            .iter()
            .find(|(place, _)| Some(place) == chosen)
            .or_else(|| swings.first())?;
        let swing = match &self.swing.draft {
            Some(draft) if draft.key == held.0.1 => draft.clone(),
            _ => held.1.clone(),
        };
        Some((held.0.clone(), swing))
    }

    pub(crate) fn choose_swing(&mut self, place: SwingPlace) {
        self.chosen = Some(place.0.clone());
        self.swing.chosen = Some(place);
        self.swing.draft = None;
        self.sway();
    }

    /// Tells the scene how to try the figure out, or to let it stand still.
    pub(crate) fn sway(&mut self) {
        let chosen = self.chosen_swing();
        let desk = &self.swing;
        let swaying = self.sways().then(|| Swaying {
            act: desk.act,
            is_playing: desk.is_playing,
            hands: Hands {
                wind: Wind {
                    speed: desk.wind,
                    turbulence: TURBULENCE,
                    ..Wind::CALM
                },
                ..Hands::default()
            },
            chosen: chosen.map(|((place, key), _)| place.element(key).to_string()),
            shows_guides: desk.shows_guides,
        });
        self.scene.lock().sway(swaying);
    }

    pub(crate) fn change_desk(&mut self, change: impl FnOnce(&mut SwingDesk)) {
        change(&mut self.swing);
        self.sway();
    }

    pub(crate) fn show_for(&mut self, purpose: Purpose) {
        self.swing.purpose = purpose;
        self.stage();
    }

    /// Turns a value while the figure swings on, without keeping it yet.
    pub(crate) fn turn_dial(&mut self, dial: Dial, end: End, value: f32) {
        let Some(((place, key), mut swing)) = self.chosen_swing() else {
            return;
        };
        dial.set(&mut swing, end, value);
        self.scene.lock().tune(rikka_model::Swing {
            name: place.element(key).to_string(),
            strands: Vec::new(),
            weave: swing.weave,
            radius: swing.radius.clone(),
            feel: swing.feel.clone(),
            limit: swing.limit.clone(),
            colliders: Vec::new(),
            meets_swings: swing.meets_swings,
        });
        self.swing.draft = Some(swing);
    }

    /// Keeps a value that was turned.
    pub(crate) fn keep_dial(&mut self, dial: Dial, end: End, value: f32) {
        self.turn_dial(dial, end, value);
        if let Some(draft) = &self.swing.draft {
            let told = dial.told(draft);
            self.set_swing(dial.field(), told);
        }
    }

    pub(crate) fn set_swing(&mut self, field: &str, value: Value) {
        let Some(((place, key), _)) = self.chosen_swing() else {
            return;
        };
        let mut fields = json!({ "part": place, "swings": [key] });
        fields[field] = value;
        self.step_then(
            &tr!("modeler.swing.changed"),
            "rig.swing",
            fields,
            |modeler, _| modeler.swing.draft = None,
        );
    }

    pub(crate) fn remove_swing(&mut self) {
        if let Some(((place, key), _)) = self.chosen_swing() {
            let fields = json!({ "swing": place.element(key) });
            self.step(&tr!("modeler.swing.remove"), "rig.remove", fields);
        }
    }

    /// Bones of the chosen part that start a row of bones and do not swing yet.
    pub(crate) fn idle_bones(&self) -> Option<(PartRef, Vec<(Name, String)>)> {
        let place = self.chosen.clone()?;
        let definition = &self.document()?.part(&place)?.definition;
        let swung: Vec<&Name> = definition
            .swings
            .iter()
            .flat_map(Swing::bones)
            .map(|bone| &bone.key)
            .collect();
        let own = |name: &Name| definition.bones.iter().any(|bone| bone.key == *name);
        let idle = definition.bones.iter().filter(|bone| {
            let starts = bone.parent.as_ref().is_none_or(|above| !own(&above.key));
            starts && bone.human.is_none() && !swung.contains(&&bone.key)
        });
        let idle = idle.map(|bone| (bone.key.clone(), bone.name.clone()));
        Some((place, idle.collect()))
    }

    pub(crate) fn add_swing(&mut self, place: &PartRef, bones: &[Name]) {
        let fields = json!({ "part": place, "bones": bones });
        self.step(&tr!("modeler.swing.add"), "rig.sway", fields);
    }

    pub(crate) fn fill_body(&mut self) {
        self.step(&tr!("modeler.swing.fill_body"), "rig.body", json!({}));
    }

    /// Lets the figure go through every act beside the window and tells what sinks in.
    pub(crate) fn check_swings(&mut self) {
        let Some(document) = self.document().cloned() else {
            return;
        };
        self.swing.is_checking = true;
        self.swing.findings = None;
        spawn_blocking_keyed(
            CHECKING,
            move || {
                let asked = Asked {
                    poses: Some(std::collections::BTreeSet::new()),
                    moving: true,
                    ..Asked::default()
                };
                let mut findings = check(&document, &asked);
                findings.retain(|finding| {
                    let mut poses = finding.poses.iter();
                    poses.any(|pose| Act::ALL.iter().any(|act| act.name() == pose))
                });
                (document, findings)
            },
            |modeler: &mut Modeler, (checked, findings)| {
                modeler.swing.is_checking = false;
                let is_current = modeler
                    .document()
                    .is_some_and(|document| Arc::ptr_eq(document, &checked));
                modeler.swing.findings = is_current.then_some(findings);
            },
        );
    }
}
