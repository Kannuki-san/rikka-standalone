//! Finds threads by their titles and by what was said in them.

mod excerpt;
mod folding;
mod index;
mod query;

pub use excerpt::Excerpt;
pub use index::{Index, Subject};
pub use query::Query;
