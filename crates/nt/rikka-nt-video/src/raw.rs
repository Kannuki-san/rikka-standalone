pub(crate) unsafe trait Raw: Copy {}

pub(crate) fn read<T: Raw>(bytes: &[u8], least: usize) -> Option<T> {
    if bytes.len() < least {
        return None;
    }
    let mut value = std::mem::MaybeUninit::<T>::zeroed();
    let len = bytes.len().min(size_of::<T>());
    unsafe {
        value
            .as_mut_ptr()
            .cast::<u8>()
            .copy_from_nonoverlapping(bytes.as_ptr(), len);
        Some(value.assume_init())
    }
}

pub(crate) fn read_all<T: Raw>(bytes: &[u8]) -> Vec<T> {
    bytes
        .chunks_exact(size_of::<T>())
        .filter_map(|chunk| read(chunk, size_of::<T>()))
        .collect()
}

macro_rules! raw {
    ($($(#[$note:meta])* $name:ident { $($field:ident: $kind:ty,)* })*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy)]
            #[repr(C, packed)]
            pub(crate) struct $name {
                $(pub(crate) $field: $kind,)*
            }

            unsafe impl crate::raw::Raw for $name {}
        )*
    };
}

pub(crate) use raw;
