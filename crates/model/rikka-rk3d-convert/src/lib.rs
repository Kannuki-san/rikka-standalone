//! Shows `.rk3d` documents as models and turns models into documents.
//!
//! [`to_model`] shows one outfit as a model that moves; it is for looking and animating, and
//! nothing turns a document into another format. [`from_model`] makes a document from a model any
//! importer read, and [`add_outfit`] puts the clothes of a model on the body of a document;
//! [`FromFile`] does both with a file. [`keep_cloth_settings`] writes what a person set on
//! shown clothes back into their document. [`Rk3dFiles`] lets programs that open models open `.rk3d`
//! files, one member per outfit.

mod container;
mod displayed;
mod error;
mod import;
mod keep;
mod mmd_names;
mod rights;
mod show;
mod skinning;
mod slots;
mod swinging;
mod unity_axes;
mod unity_names;
mod uv;

pub use container::{BODY, Rk3dFiles, outfit_of};
pub use error::{Error, Result};
pub use import::{Added, Converted, FromFile, FromModel, add_outfit, from_model};
pub use keep::{keep_cloth_settings, save_cloth_settings};
pub use rights::permissions_of;
pub use show::{IMPORTER, ShownModel, show, to_model, to_model_without};

const ENGLISH: &str = "en";
const ORDERS_IN_A_LAYER: i32 = 1 << 16;
