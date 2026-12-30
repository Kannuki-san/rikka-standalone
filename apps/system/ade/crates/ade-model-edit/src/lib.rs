//! The changes a model goes through, one [`Step`] at a time.
//!
//! [`Step::read`] takes a step from its name and fields, and [`apply`] runs a list of them on a
//! copy of a document: every step lands, or the document stays as it was.

mod bench;
mod cloth;
mod combine;
mod dress;
mod fit;
mod handover;
mod joined;
mod line;
mod look;
mod mesh;
mod modify;
mod paint;
mod rig;
mod rights;
mod shape;
mod sight;
mod slit;
mod step;
mod unwrap;
mod value;
mod weights;
mod wheres;

pub use bench::{Applied, Followed, Refusal, Sight, Supplies, apply, chosen, rebuild};
pub use look::{UV_LAYER, picture};
pub use paint::{Layer, bake, layers};
pub use sight::{Side, SightFrom};
pub use step::Step;
pub use value::Hue;
pub use wheres::{Chosen, Where};

/// A refusal in words, for whoever asked.
pub type Told<T> = Result<T, String>;
