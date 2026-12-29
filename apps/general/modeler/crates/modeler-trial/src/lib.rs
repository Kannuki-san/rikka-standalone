//! Tries out how a model swings: the figure walks, jumps and turns, someone pulls its hair, and
//! the wind blows. Needs neither a window nor a GPU.

mod act;
mod rehearsal;
mod trial;

pub use act::Act;
pub use rehearsal::Rehearsal;
pub use rikka_physics_bones::Pull;
pub use rikka_physics_tailor::Wind;
pub use trial::{Hands, Trial};

/// A refusal in words.
pub type Told<T> = Result<T, String>;

fn words(error: impl std::fmt::Display) -> String {
    error.to_string()
}
