//! Carries out what an agent orders on a video project, one order after another on a thread of
//! its own, and shows whoever watches how the project stands.

mod activity;
mod change;
mod desk;
mod export;
mod files;
mod held;
mod reads;
mod view;
mod workshop;

pub use activity::{Activity, Shown, Work};
pub use workshop::{Folders, Workshop};

use ade_bench::Told;

fn words(error: impl std::fmt::Display) -> String {
    error.to_string()
}
