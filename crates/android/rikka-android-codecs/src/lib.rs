//! Android's video decoders on the graphics processor of the host: a component
//! store of Codec 2.0. What a decoder can be told is what the software decoder
//! of the same kind knows, which answers for that; the pictures come from here.

mod color;
mod component;
mod failure;
mod graphics;
mod inputs;
mod interface;
mod kinds;
mod outputs;
mod params;
mod pool;
mod store;
mod work;
mod worker;

pub use crate::graphics::{Graphics, Images, Machine};
pub use crate::params::{Param, params};
pub use crate::store::store;

/// The name under which Android looks for the store.
pub const SERVICE: &str = "android.hardware.media.c2.IComponentStore/default";
/// The name of the store with the software decoders.
pub const SOFTWARE_SERVICE: &str = "android.hardware.media.c2.IComponentStore/software";
/// What `/vendor/etc/media_codecs_c2.xml` says about the decoders.
pub const DESCRIPTION: &str = include_str!("../data/media_codecs_c2.xml");
