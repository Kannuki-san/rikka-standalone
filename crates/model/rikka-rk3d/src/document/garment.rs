use std::collections::BTreeMap;

use rikka_model_core::{Fabric, Holding, Sliders};
use serde::{Deserialize, Serialize};

use crate::key::{Key, KeyMaker};
use crate::reference::{ElementRef, PartRef, Scope};

/// What makes a part cloth: what it is made of, where it is held, and how it opens.
///
/// Whatever no [`Hold`] keeps in place moves freely and rests on the body by contact alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Garment {
    pub fabric: Fabric,
    /// Regions of another fabric, such as a stiff collar.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fabrics: BTreeMap<ElementRef, Fabric>,
    pub natural: NaturalShape,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<Hold>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elastics: Vec<Elastic>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openings: Vec<Opening>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fasteners: Vec<Fastener>,
}

impl Garment {
    #[must_use]
    pub fn new(fabric: Fabric) -> Garment {
        Garment {
            fabric,
            fabrics: BTreeMap::new(),
            natural: NaturalShape::Modelled,
            holds: Vec::new(),
            elastics: Vec::new(),
            openings: Vec::new(),
            fasteners: Vec::new(),
        }
    }

    #[must_use]
    pub fn opening(&self, key: &Key) -> Option<&Opening> {
        self.openings.iter().find(|opening| opening.key == *key)
    }

    #[must_use]
    pub fn fastener(&self, key: &Key) -> Option<&Fastener> {
        self.fasteners.iter().find(|fastener| fastener.key == *key)
    }

    /// The region of the part `home` to list the faces of a hold in, so that nothing else of the
    /// garment changes with them: the one it has, or one named like it, or a new one beside those
    /// that are `taken`.
    #[must_use]
    pub fn region_of_hold<'k>(
        &self,
        hold: &Key,
        home: &PartRef,
        taken: impl IntoIterator<Item = &'k Key>,
    ) -> Key {
        let scope = Scope::Part(home.clone());
        let own = self.holds.iter().find(|known| known.key == *hold);
        let own = own
            .map(|known| known.region.resolved(&scope))
            .filter(|region| region.scope == scope)
            .map(|region| region.key);
        let is_free = |key: &Key| {
            let region = home.element(key.clone());
            let is_it = |used: &ElementRef| used.resolved(&scope) == region;
            let others = self.holds.iter().filter(|known| known.key != *hold);
            let mut fasteners = self.fasteners.iter();
            !self.fabrics.keys().any(is_it)
                && !others.map(|known| &known.region).any(is_it)
                && !fasteners.any(|fastener| fastener.regions().any(is_it))
        };
        let known = own.into_iter().chain([hold.clone()]).find(is_free);
        known.unwrap_or_else(|| KeyMaker::with_taken(taken).make(&format!("{hold}-held"), "held"))
    }
}

/// The shape in which the cloth is neither stretched nor pressed together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum NaturalShape {
    /// The mesh at rest.
    Modelled,
    /// The mesh as its bones carry it in one of the poses of the model.
    Posed { pose: Key },
    /// The mesh laid flat, as a sewing pattern. Bending still follows the mesh at rest.
    Pattern {
        uv_map: Key,
        /// The side of the unit square, in metres.
        size: f32,
    },
}

/// A region that does not move as it likes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub key: Key,
    pub region: ElementRef,
    pub to: HoldTo,
    pub how: Holding,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum HoldTo {
    /// The skin under the region.
    Body,
    /// The surface of another part, as a trim on a coat.
    Part { part: PartRef },
}

/// A band that draws itself together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Elastic {
    pub key: Key,
    pub path: ElementRef,
    /// Joins the end of the path to its start, as around a waist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
    /// Its length without tension as a share of the natural length, above 0 and at most 1.
    pub relaxed: f32,
    /// The pull at twice the relaxed length, in newtons.
    pub tension: f32,
}

/// Two edges that part when nothing fastens them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub key: Key,
    pub name: String,
    /// Paths along both edges, running the same way. The first lies over the second.
    pub edges: [ElementRef; 2],
}

/// Something that keeps cloth together until it is undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fastener {
    pub key: Key,
    pub name: String,
    /// The faces that look like it and stay with its first side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<ElementRef>,
    /// The pull that tears it open, in newtons. It never gives way without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f32>,
    pub closure: Closure,
}

impl Fastener {
    fn regions(&self) -> impl Iterator<Item = &ElementRef> {
        let taped = match &self.closure {
            Closure::Tape { sides } => &sides[..],
            _ => &[],
        };
        self.shown.iter().chain(taped)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Closure {
    Button {
        on: ClothPoint,
        hole: ClothPoint,
    },
    Snap {
        sides: [ClothPoint; 2],
    },
    Hook {
        on: ClothPoint,
        eye: ClothPoint,
    },
    /// Teeth along an opening. Zero is the start of its edges and one their end.
    Zipper {
        opening: Key,
        sliders: Sliders,
    },
    /// Hook-and-loop tape or anything else that sticks over an area.
    Tape {
        sides: [ElementRef; 2],
    },
    /// A strap through a buckle.
    Buckle {
        strap: ElementRef,
        buckle: ClothPoint,
        /// Where the strap has holes, as shares of its length.
        holes: Vec<f32>,
        /// Which of them is used.
        hole: u32,
    },
    /// A cord that runs through pairs of eyelets, from the first pair to the last.
    Lacing {
        eyelets: Vec<[ClothPoint; 2]>,
        /// The gap it leaves between both sides, in metres.
        gap: f32,
    },
    /// Two bands tied where they meet. Undone, both hang free.
    Tie {
        ends: [ElementRef; 2],
        knot: ClothPoint,
    },
}

/// A place on a path, so that it stays where it was sewn when the mesh is made anew.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClothPoint {
    pub path: ElementRef,
    /// The share of the length of the path before it, from 0 to 1.
    pub at: f32,
}

impl Closure {
    /// The single places it joins.
    pub fn points(&self) -> impl Iterator<Item = &ClothPoint> {
        let (single, pairs): (Vec<&ClothPoint>, &[[ClothPoint; 2]]) = match self {
            Self::Button {
                on: one,
                hole: other,
            }
            | Self::Hook {
                on: one,
                eye: other,
            }
            | Self::Snap {
                sides: [one, other],
            } => (vec![one, other], &[]),
            Self::Buckle { buckle: point, .. } | Self::Tie { knot: point, .. } => {
                (vec![point], &[])
            }
            Self::Lacing { eyelets, .. } => (Vec::new(), eyelets),
            Self::Zipper { .. } | Self::Tape { .. } => (Vec::new(), &[]),
        };
        single.into_iter().chain(pairs.iter().flatten())
    }

    pub(crate) fn points_mut(&mut self) -> Vec<&mut ClothPoint> {
        match self {
            Self::Button {
                on: one,
                hole: other,
            }
            | Self::Hook {
                on: one,
                eye: other,
            }
            | Self::Snap {
                sides: [one, other],
            } => vec![one, other],
            Self::Buckle { buckle: point, .. } | Self::Tie { knot: point, .. } => vec![point],
            Self::Lacing { eyelets, .. } => eyelets.iter_mut().flatten().collect(),
            Self::Zipper { .. } | Self::Tape { .. } => Vec::new(),
        }
    }
}
