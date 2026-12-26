//! The journal of changes a volume of NTFS keeps, which programs read to learn
//! what happened to files since they last looked.

mod journal;
mod query;
mod record;

pub use journal::Journal;
pub use query::{Query, Refusal};
pub use record::{Change, reason};
