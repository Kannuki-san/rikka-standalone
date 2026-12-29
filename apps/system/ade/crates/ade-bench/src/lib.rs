//! What every workshop of ADE stands on: a thread that takes orders in turn, the GPU it draws
//! with once an order needs it, and the words all of them use.

mod bench;
mod engine;
mod output;

pub use bench::{Bench, Craft};
pub use engine::Engine;
pub use output::{make_room, replaceable, with_news};

/// An answer, or a refusal in words for whoever asked.
pub type Told<T> = Result<T, String>;
