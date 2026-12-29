//! The types of Vulkan, named as in the specification without their prefix.

mod boolean;
mod chain;
mod enumeration;
mod extension;
mod flags;
mod handle;
mod record;
mod result;

pub use boolean::{Bool32, FALSE, TRUE};
pub use chain::{Extends, TaggedStructure};
pub use extension::ExtensionSet;
pub use generated::*;
pub use handle::Handle;

#[allow(
    non_camel_case_types,
    clippy::identity_op,
    clippy::missing_const_for_fn,
    clippy::should_implement_trait,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::unnecessary_cast,
    clippy::wrong_self_convention
)]
mod generated {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::marker::PhantomData;

    use super::enumeration::enumeration;
    use super::extension::extensions;
    use super::flags::flags;
    use super::handle::{dispatched_handle, handle};
    use super::record::{missing, record, tagged_record, text, union_record};
    use super::{Bool32, Extends, chain};

    include!(concat!(env!("OUT_DIR"), "/types.rs"));
}

impl ColorComponentFlags {
    /// Every component.
    pub const RGBA: Self = Self::R.union(Self::G).union(Self::B).union(Self::A);
}

impl PhysicalDeviceMemoryProperties {
    /// The first type of memory among `allowed`, one bit for each, that has all
    /// of `wanted`.
    #[must_use]
    pub fn find_type(&self, allowed: u32, wanted: MemoryPropertyFlags) -> Option<u32> {
        let mut types = (0..).zip(self.memory_types());
        types
            .find(|(at, kind)| allowed & (1 << at) != 0 && kind.property_flags.contains(wanted))
            .map(|(at, _)| at)
    }
}

/// A version of Vulkan as drivers and loaders tell it.
#[must_use]
pub const fn version(major: u32, minor: u32, patch: u32) -> u32 {
    (major << 22) | (minor << 12) | patch
}

/// The major and minor number of a version.
#[must_use]
pub const fn version_parts(version: u32) -> (u32, u32) {
    ((version >> 22) & 0x7f, (version >> 12) & 0x3ff)
}

pub const API_VERSION_1_0: u32 = version(1, 0, 0);
pub const API_VERSION_1_4: u32 = version(1, 4, 0);
