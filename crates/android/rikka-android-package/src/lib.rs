//! Reads the packages Android apps come in: what their manifest declares, the
//! values of their resources, and who signed them.

mod app_files;
mod attributes;
mod container;
mod der;
mod document;
mod duties;
mod error;
mod jar;
mod manifest;
mod package;
mod pool;
mod read;
mod resources;
mod signature;

pub use app_files::AppFiles;
pub use container::{Contents, unpack};
pub use document::{Attribute, Document, Element};
pub use duties::{Duty, Work};
pub use error::{Error, Result};
pub use manifest::{Declared, Feature, Manifest, Provider};
pub use package::Package;
pub use read::Value;
pub use resources::{Picture, Resources, Selection};
pub use signature::{Predecessor, Signer};
