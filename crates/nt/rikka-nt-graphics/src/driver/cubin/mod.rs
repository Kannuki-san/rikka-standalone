//! Kernels for the cores of NVIDIA's cards within the commands of Direct3D,
//! which DLSS is made of.
//!
//! Programs name devices, contexts and resources by the objects the runtimes
//! gave them, which this driver never sees. What leads from those to its own
//! are calls of the objects that come out at the driver on the same thread:
//! see [`caught`] and [`launch`].

mod caught;
mod images;
mod kernel;
mod launch;
mod object;

use rikka_vulkan::vk;

pub use super::d3d12::cores::{
    Kind, ShownSurface, capture_surface, independent_number, surface_number, texture_number,
    texture_number_of_long,
};
pub(in crate::driver) use caught::{catch_view, set_priority};
pub use images::{
    LongMade, Made, create_changing_view, create_long_image, create_long_surface,
    create_long_texture, create_reading_view, create_sampler, place_of, texture_of,
};
pub use kernel::{
    Shader, create_function, create_module, create_shader, destroy_function, destroy_module,
    destroy_shader,
};
pub use launch::{Launch, Runtime, launch};
pub(in crate::driver) use launch::{Launches, launch_in, take};

use crate::gpu::Error;
use crate::gpu::cuda::Cuda;

/// Why something for the cores did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The card or its driver does not have it.
    Unsupported,
    /// Something the program named is not there.
    Invalid,
    Failed,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        tracing::error!("work for cores failed: {error}");
        match error {
            Error::Call(vk::Result::ERROR_FEATURE_NOT_PRESENT) => Self::Unsupported,
            _ => Self::Failed,
        }
    }
}

impl From<rikka_nt_abi::NtStatus> for Failure {
    fn from(_: rikka_nt_abi::NtStatus) -> Self {
        Self::Invalid
    }
}

fn cuda() -> Result<&'static Cuda, Failure> {
    Cuda::current().ok_or(Failure::Unsupported)
}

/// The version of the cores, or nothing where kernels do not run.
#[must_use]
pub fn version() -> Option<[u32; 2]> {
    Cuda::current().map(Cuda::version)
}
