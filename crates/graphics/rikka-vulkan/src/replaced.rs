use std::ffi::c_void;
use std::mem::transmute;
use std::sync::Arc;

use crate::{ReplacedCommands, vk};

/// Commands newer ones have replaced, for devices of programs that use them.
///
/// Nothing Rikka draws itself needs one; what stands between a program and the
/// driver has to speak as the program does.
#[derive(Clone)]
pub struct Replaced {
    pub(crate) handle: vk::Device,
    pub(crate) commands: Arc<ReplacedCommands>,
}

impl Replaced {
    /// The replaced commands `find` knows for a device.
    ///
    /// # Safety
    ///
    /// The device must exist, `find` must know its commands, and the driver
    /// must stay loaded for as long as a clone is used.
    #[must_use]
    pub unsafe fn from_raw(handle: vk::Device, find: vk::PFN_vkGetDeviceProcAddr) -> Self {
        let commands = ReplacedCommands::load(|name| {
            let found = unsafe { find(handle, name.as_ptr()) };
            unsafe { transmute::<vk::PFN_vkVoidFunction, *const c_void>(found) }
        });
        Self {
            handle,
            commands: Arc::new(commands),
        }
    }

    #[must_use]
    pub fn commands(&self) -> &ReplacedCommands {
        &self.commands
    }
}

impl std::fmt::Debug for Replaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Replaced").field(&self.handle).finish()
    }
}
