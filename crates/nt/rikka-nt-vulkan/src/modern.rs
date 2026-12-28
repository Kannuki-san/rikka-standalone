use std::ffi::c_void;

use ash::vk;

macro_rules! structures {
    ($($(#[$meta:meta])* $name:ident = $kind:literal { $($field:ident: $of:ty,)* })*) => {
        $(
            $(#[$meta])*
            #[derive(Debug)]
            #[repr(C)]
            pub(crate) struct $name {
                kind: vk::StructureType,
                next: *const c_void,
                $(pub(crate) $field: $of,)*
            }

            unsafe impl vk::TaggedStructure for $name {
                const STRUCTURE_TYPE: vk::StructureType = vk::StructureType::from_raw($kind);
            }
        )*
    };
}

structures! {
    SurfaceCapabilitiesPresentId2 = 1_000_479_000 {
        is_supported: vk::Bool32,
    }
    PresentId2 = 1_000_479_001 {
        count: u32,
        names: *const u64,
    }
    SurfaceCapabilitiesPresentWait2 = 1_000_480_000 {
        is_supported: vk::Bool32,
    }
    PresentWait2Info = 1_000_480_002 {
        name: u64,
        timeout: u64,
    }
}
