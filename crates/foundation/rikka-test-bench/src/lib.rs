//! What the benchmarks of Rikka's own crates share: their arguments, their timings, samples that
//! each start from a fresh process and work stepped by growing numbers of workers.

mod arguments;
mod fresh;
mod timings;
mod workers;

pub use arguments::Arguments;
pub use fresh::{Sample, in_fresh_processes};
pub use timings::{Timings, micros, millis};
pub use workers::{Stepped, step_with_workers};
