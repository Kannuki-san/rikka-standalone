use std::ffi::{CStr, c_char};

use super::Bool32;

macro_rules! record {
    ($name:ident $(<$lifetime:lifetime>)?) => {
        unsafe impl Send for $name $(<$lifetime>)? {}
        unsafe impl Sync for $name $(<$lifetime>)? {}

        impl Default for $name $(<$lifetime>)? {
            fn default() -> Self {
                unsafe { std::mem::zeroed() }
            }
        }
    };
}

macro_rules! tagged_record {
    ($name:ident $(<$lifetime:lifetime>)?, $tag:literal) => {
        unsafe impl Send for $name $(<$lifetime>)? {}
        unsafe impl Sync for $name $(<$lifetime>)? {}

        unsafe impl super::TaggedStructure for $name $(<$lifetime>)? {
            const STRUCTURE_TYPE: StructureType = StructureType::from_raw($tag);
        }

        impl Default for $name $(<$lifetime>)? {
            fn default() -> Self {
                Self {
                    s_type: <Self as super::TaggedStructure>::STRUCTURE_TYPE,
                    ..unsafe { std::mem::zeroed() }
                }
            }
        }
    };
}

macro_rules! union_record {
    ($name:ident $(<$lifetime:lifetime>)?, $short:literal) => {
        super::record::record!($name $(<$lifetime>)?);

        impl std::fmt::Debug for $name $(<$lifetime>)? {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct($short).finish_non_exhaustive()
            }
        }
    };
}

pub(crate) use {record, tagged_record, union_record};

pub(super) fn text(characters: &[c_char]) -> &CStr {
    let bytes = unsafe { &*(std::ptr::from_ref(characters) as *const [u8]) };
    CStr::from_bytes_until_nul(bytes).expect("drivers end their strings")
}

pub(super) fn missing<const COUNT: usize>(
    features: [(&'static str, Bool32, Bool32); COUNT],
) -> impl Iterator<Item = &'static str> {
    let missing = features
        .into_iter()
        .filter(|(_, wanted, offered)| wanted.get() && !offered.get());
    missing.map(|(name, ..)| name)
}
