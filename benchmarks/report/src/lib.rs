mod chart;
mod engines;
mod error;
mod format;
mod machine;
mod pages;
mod readme;
mod render;
mod results;
mod suite;
mod workspace;

pub use criterion::{BatchSize, Bencher};
pub use error::{Error, Result};
pub use pages::suites;
pub use render::{Rendered, render};
pub use results::{Case, Measured, Results, Unit};
pub use suite::{Comparison, Mode, Suite};
pub use workspace::Workspace;
