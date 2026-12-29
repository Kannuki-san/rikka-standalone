macro_rules! enumeration {
    ($name:ident, $official:literal $($value:ident = $raw:literal)*) => {
        #[doc(alias = $official)]
        #[repr(transparent)]
        #[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i32);

        impl $name {
            $(pub const $value: Self = Self($raw);)*

            #[must_use]
            pub const fn from_raw(raw: i32) -> Self {
                Self(raw)
            }

            #[must_use]
            pub const fn as_raw(self) -> i32 {
                self.0
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                const NAMES: &[(i32, &str)] = &[$(($raw, stringify!($value))),*];
                super::enumeration::describe(f, stringify!($name), self.0, NAMES)
            }
        }
    };
}

pub(crate) use enumeration;

pub(super) fn describe(
    f: &mut std::fmt::Formatter<'_>,
    owner: &str,
    raw: i32,
    names: &[(i32, &str)],
) -> std::fmt::Result {
    match names.iter().find(|(value, _)| *value == raw) {
        Some((_, name)) => f.write_str(name),
        None => write!(f, "{owner}({raw})"),
    }
}
