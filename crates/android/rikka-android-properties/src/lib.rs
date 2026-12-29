//! Android's system properties: the shared memory every program reads them
//! from, and the `build.prop` files they start with.

mod area;
mod build_prop;
mod error;

pub use area::{Area, VALUE_LIMIT};
pub use build_prop::Properties;
pub use error::{Error, Result};
