mod fabric;

use glam::Vec3;
use serde::{Deserialize, Serialize};

pub use fabric::{Fabric, FabricMeasure};

use crate::coordinates::Conversion;
use crate::extension::Extension;
use crate::node::NodeId;

/// How a region is kept in place.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Holding {
    /// Sewn or glued on: it follows exactly and only lets go when it is told to.
    Fixed,
    /// Lies close, slides when pulled along and comes off when pulled away.
    Clinging {
        /// How hard it presses, in newtons per square metre.
        pressure: f32,
        /// The pull that lifts it off, in newtons per square metre.
        peel: f32,
    },
}

impl Holding {
    /// As close as a well-fitting top lies.
    pub const CLOSE: Holding = Holding::Clinging {
        pressure: 60.0,
        peel: 120.0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sliders {
    /// One that opens from the end down to the start.
    One,
    /// One from either end.
    Two,
}

/// What a [`Hold`] keeps its vertices on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldTo {
    /// Where the bones carry them.
    Body,
    /// The surface of the garment at this place in [`Garments::garments`].
    Garment(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub name: String,
    pub to: HeldTo,
    pub how: Holding,
    pub vertices: Vec<u32>,
}

/// A band that draws itself together.
#[derive(Clone, Debug, PartialEq)]
pub struct Elastic {
    pub name: String,
    pub path: Vec<u32>,
    /// Its length without tension as a share of the natural length.
    pub relaxed: f32,
    /// The pull at twice the relaxed length, in newtons.
    pub tension: f32,
}

/// Two edges that part when nothing fastens them, running the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    pub name: String,
    pub edges: [Vec<u32>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FastenerKind {
    Button,
    Snap,
    Hook,
    Zipper(Sliders),
    Tape,
    Buckle,
    Lacing,
    Tie,
}

impl FastenerKind {
    /// One of every kind; the zipper has one slider.
    pub const ALL: [FastenerKind; 8] = [
        FastenerKind::Button,
        FastenerKind::Snap,
        FastenerKind::Hook,
        FastenerKind::Zipper(Sliders::One),
        FastenerKind::Tape,
        FastenerKind::Buckle,
        FastenerKind::Lacing,
        FastenerKind::Tie,
    ];

    /// The kind of [`FastenerKind::ALL`] with this [name](FastenerKind::name).
    #[must_use]
    pub fn named(name: &str) -> Option<FastenerKind> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            FastenerKind::Button => "button",
            FastenerKind::Snap => "snap",
            FastenerKind::Hook => "hook",
            FastenerKind::Zipper(_) => "zipper",
            FastenerKind::Tape => "tape",
            FastenerKind::Buckle => "buckle",
            FastenerKind::Lacing => "lacing",
            FastenerKind::Tie => "tie",
        }
    }
}

/// Two vertices a fastener keeps together. The second may be of another garment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FastenerLink {
    pub from: u32,
    pub to: GarmentPoint,
    /// How far both may part, in metres. Without it, as far as they are modelled.
    pub gap: Option<f32>,
    /// The share of the length of the fastener before it, from 0 to 1.
    pub at: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GarmentPoint {
    pub garment: usize,
    pub vertex: u32,
}

/// Something that keeps cloth together until it is undone.
#[derive(Clone, Debug, PartialEq)]
pub struct Fastener {
    /// Unique within the model.
    pub name: String,
    pub title: String,
    pub kind: FastenerKind,
    /// The pull that tears it open, in newtons. It never gives way without one.
    pub strength: Option<f32>,
    pub links: Vec<FastenerLink>,
    /// The vertices that look like it and stay with its first side.
    pub shown: Vec<u32>,
}

/// One part that is cloth. Its vertices are a run of the mesh of `node`, and every other field
/// counts them from the start of the run.
#[derive(Clone, Debug, PartialEq)]
pub struct Garment {
    /// Unique within the model.
    pub name: String,
    pub title: String,
    pub node: NodeId,
    pub first: u32,
    pub count: u32,
    pub fabrics: Vec<Fabric>,
    /// The fabric of every vertex, or nothing when all are of the first.
    pub fabric_of: Vec<u8>,
    /// Where every vertex would be if the cloth were neither stretched nor pressed together, or
    /// nothing when that is where it is modelled. Only distances within one triangle count.
    pub natural: Vec<Vec3>,
    pub holds: Vec<Hold>,
    pub elastics: Vec<Elastic>,
    pub openings: Vec<Opening>,
    pub fasteners: Vec<Fastener>,
}

/// What of a model is cloth and how it is held and fastened, in physical terms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Garments {
    pub garments: Vec<Garment>,
}

impl Garments {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.garments.is_empty()
    }

    pub fn fasteners(&self) -> impl Iterator<Item = &Fastener> {
        self.garments.iter().flat_map(|garment| &garment.fasteners)
    }
}

impl Extension for Garments {
    const NAME: &'static str = "garments";

    fn convert(&mut self, conversion: &Conversion) {
        for garment in &mut self.garments {
            for point in &mut garment.natural {
                *point = conversion.point(*point);
            }
            for fastener in &mut garment.fasteners {
                for link in &mut fastener.links {
                    link.gap = link.gap.map(|gap| gap * conversion.scale());
                }
            }
        }
    }
}
