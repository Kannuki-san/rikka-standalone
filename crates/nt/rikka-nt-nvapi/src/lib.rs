//! NVAPI for Windows programs: `nvapi64.dll` and `nvapi.dll`, which tell them
//! about the NVIDIA card they run on, with numbers of the driver of the host.

mod chip;
mod cores;
mod direct3d;
mod display;
mod general;
mod gpu;
mod handles;
mod machine;
mod ngx;
mod pace;
mod profiles;
mod settings;
mod status;
pub mod structures;
mod table;
mod version;

pub use chip::Chip;
pub use ngx::{ngx_files, ngx_values};
pub use table::{functions, nvapi_libraries};
pub use version::DriverVersion;
