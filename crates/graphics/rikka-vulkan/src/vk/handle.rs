use super::ObjectType;

/// Something the driver made, named by a number.
pub trait Handle: Copy {
    const TYPE: ObjectType;

    fn as_raw(self) -> u64;

    fn from_raw(raw: u64) -> Self;
}

macro_rules! handle_of {
    ($name:ident, $official:literal, $object_type:literal, $raw:ty) => {
        #[doc(alias = $official)]
        #[repr(transparent)]
        #[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($raw);

        impl $name {
            #[must_use]
            pub const fn null() -> Self {
                Self(0)
            }

            #[must_use]
            pub const fn is_null(self) -> bool {
                self.0 == 0
            }

            #[must_use]
            pub const fn as_raw(self) -> u64 {
                self.0 as u64
            }

            #[must_use]
            pub const fn from_raw(raw: u64) -> Self {
                Self(raw as $raw)
            }
        }

        impl super::Handle for $name {
            const TYPE: ObjectType = ObjectType::from_raw($object_type);

            fn as_raw(self) -> u64 {
                self.as_raw()
            }

            fn from_raw(raw: u64) -> Self {
                Self::from_raw(raw)
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}({:#x})", stringify!($name), self.0)
            }
        }
    };
}

macro_rules! handle {
    ($name:ident, $official:literal, $object_type:literal) => {
        super::handle::handle_of!($name, $official, $object_type, u64);
    };
}

macro_rules! dispatched_handle {
    ($name:ident, $official:literal, $object_type:literal) => {
        super::handle::handle_of!($name, $official, $object_type, usize);
    };
}

pub(crate) use {dispatched_handle, handle, handle_of};
