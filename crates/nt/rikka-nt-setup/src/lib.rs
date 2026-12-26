//! Brings Windows from Microsoft into a folder: the files programs need, with
//! what Windows knows of them. Nothing else of it is downloaded.

mod error;
mod job;
mod links;
mod plan;
mod progress;
mod release;
mod remote;
mod selection;
mod writer;

pub use error::{Error, Result};
pub use job::{Job, Order};
pub use progress::{Outcome, Phase, Status};
pub use release::Release;
pub use selection::Selection;
