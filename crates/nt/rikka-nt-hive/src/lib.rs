//! Reads and writes registry hives, the files Windows keeps its registry in,
//! and the changes made to them since.

pub mod changes;
mod hive;
pub mod journal;
mod key;
mod writer;

pub use hive::{Error, Hive, Result};
pub use journal::Change;
pub use key::{Key, Value, folded};
pub use writer::{Tree, TreeValue};
