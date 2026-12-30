//! A figure whose clothes move as cloth while it goes through a [`Trial`]: its fasteners open and
//! close, its garments come off, and [`Dressed::fits`] measures how everything sits.
//!
//! [`Trial`]: rikka_physics_trial::Trial

mod dressed;
mod error;
mod fit;
mod pull;
mod ways;

pub use dressed::Dressed;
pub use error::{Error, Result};
pub use fit::{Fit, Place};
pub use rikka_physics_cloth::{Drape, Strain};
pub use rikka_physics_tailor::{Fastener, Quality};
