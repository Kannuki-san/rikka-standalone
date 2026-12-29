//! Carries out what an agent orders on pictures, one order after another on a thread of its own,
//! and shows whoever watches how the pictures stand.

mod activity;
mod compose;
mod describe;
mod desk;
mod edit;
mod files;
mod held;
mod history;
mod layers;
mod material;
mod measure;
mod objects;
mod pixels;
mod selection;
mod view;
mod workshop;

pub use activity::{Activity, Shown, Work};
pub use workshop::Workshop;

use ade_bench::Told;

fn words(error: impl std::fmt::Display) -> String {
    error.to_string()
}
