//! The services Android apps rely on, answered on behalf of the desktop: what
//! `system_server` does on a device.

mod activities;
mod activity_manager;
mod activity_task_manager;
mod alarms;
mod allocator;
mod clipboard;
mod completions;
mod connectivity;
mod daemons;
mod device;
mod displays;
mod error;
mod happenings;
mod icons;
mod input;
mod input_manager;
mod input_method;
mod jobs;
mod keeper;
mod keyboard;
mod logs;
mod matching;
mod media_sessions;
mod network_link;
mod notifications;
mod package_manager;
mod packages;
mod presenter;
mod processes;
mod quiet_services;
mod service_manager;
mod settings;
mod shared_memory;
mod small_services;
mod storage;
mod surfaces;
mod system;
mod transactions;
mod vsync;
mod windows;

pub use device::Device;
pub use error::{Error, Result};
pub use keeper::{Keeper, Start};
pub use logs::receive_logs;
pub use system::{Place, System};
