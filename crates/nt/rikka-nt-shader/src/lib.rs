//! Turns the shaders of Direct3D into SPIR-V.

mod dxbc;
mod dxil;
mod emit;
mod error;
pub mod legacy;
mod spirv;
mod types;

pub use dxil::Library;
pub use emit::{
    HANDLE_STEP_BITS, NOTE_WORDS, ROOT_WORDS, RangeKind, RootConstants, RootRange, RootSampler,
    RootView, Roots, sets,
};
pub use error::{Error, Result};
/// The stage a shader is for.
///
/// # Errors
///
/// Fails when the code is not one of a shader.
pub fn stage_of(code: &[u32]) -> Result<Stage> {
    if dxil::is_dxil(code) {
        dxil::stage_of(code)
    } else {
        dxbc::stage_of(code)
    }
}

/// Translates bytecode of any version, given as what lies in its container.
///
/// # Errors
///
/// Fails when the code is damaged or does something nobody has taught this
/// crate yet.
pub fn compile(
    code: &[u32],
    interface: &Interface,
    adaptation: &Adaptation,
    processor: Processor,
) -> Result<Compiled> {
    if dxil::is_dxil(code) {
        dxil::compile(code, adaptation, processor)
    } else {
        dxbc::compile(code, interface, adaptation, processor)
    }
}

/// What a pixel shader takes that a mesh shader gives for each primitive.
///
/// # Errors
///
/// Fails when either is no shader of its kind.
pub fn primitive_inputs(mesh: &[u32], pixel: &[u32]) -> Result<Vec<PrimitiveInput>> {
    dxil::primitive_inputs(mesh, pixel)
}

pub use types::{
    Adaptation, Binding, Compiled, Component, Element, Interface, Primitive, PrimitiveInput,
    PrimitiveSource, Processor, Slot, Stage, StreamOutput, Tessellation,
};
