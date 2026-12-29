//! Reads the registry of Vulkan that Khronos publishes and writes the bindings
//! of `rikka-vulkan` from it.
//!
//! The registry says which commands newer ones have replaced, so bindings hold
//! what is current and name the few replaced commands they still need.

mod code;
mod declaration;
mod depends;
mod emit;
mod error;
mod model;
mod names;
mod parse;
mod selection;

pub use declaration::{Declaration, Length, Pointer};
pub use emit::{Bindings, bindings};
pub use error::{Error, Result};
pub use model::{
    Block, Command, Constant, Enumeration, Flags, FunctionPointer, Handle, Member, Origin, Record,
    Registry, Require, Type, Value,
};
pub use selection::{Selected, Selection};

const REGISTRY: &str = include_str!("../xml/vk.xml");
const VIDEO: &str = include_str!("../xml/video.xml");

impl Registry {
    /// The registry this crate carries, with the codec headers of Vulkan Video.
    ///
    /// # Errors
    ///
    /// Fails when the registry is not what its schema promises.
    pub fn khronos() -> Result<Self> {
        let mut registry = Self::default();
        parse::read(&mut registry, REGISTRY)?;
        parse::read(&mut registry, VIDEO)?;
        Ok(registry)
    }
}
