macro_rules! flags {
    ($name:ident: $raw:ty, $official:literal $($flag:ident = $bits:literal)*) => {
        #[doc(alias = $official)]
        #[repr(transparent)]
        #[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($raw);

        impl $name {
            $(pub const $flag: Self = Self($bits);)*

            #[must_use]
            pub const fn empty() -> Self {
                Self(0)
            }

            #[must_use]
            pub const fn from_raw(raw: $raw) -> Self {
                Self(raw)
            }

            #[must_use]
            pub const fn as_raw(self) -> $raw {
                self.0
            }

            #[must_use]
            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            #[must_use]
            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            #[must_use]
            pub const fn intersects(self, other: Self) -> bool {
                self.0 & other.0 != 0
            }

            #[must_use]
            pub const fn union(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            #[must_use]
            pub const fn without(self, other: Self) -> Self {
                Self(self.0 & !other.0)
            }

            /// These where `is_wanted`, else none.
            #[must_use]
            pub const fn when(self, is_wanted: bool) -> Self {
                match is_wanted {
                    true => self,
                    false => Self(0),
                }
            }
        }

        impl std::ops::BitOr for $name {
            type Output = Self;

            fn bitor(self, other: Self) -> Self {
                self.union(other)
            }
        }

        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, other: Self) {
                self.0 |= other.0;
            }
        }

        impl std::ops::BitAnd for $name {
            type Output = Self;

            fn bitand(self, other: Self) -> Self {
                Self(self.0 & other.0)
            }
        }

        impl std::ops::BitAndAssign for $name {
            fn bitand_assign(&mut self, other: Self) {
                self.0 &= other.0;
            }
        }

        impl std::ops::Not for $name {
            type Output = Self;

            fn not(self) -> Self {
                Self(!self.0)
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                const NAMES: &[(u64, &str)] = &[$(($bits, stringify!($flag))),*];
                super::flags::describe(f, u64::from(self.0), NAMES)
            }
        }
    };
}

pub(crate) use flags;

pub(super) fn describe(
    f: &mut std::fmt::Formatter<'_>,
    bits: u64,
    names: &[(u64, &str)],
) -> std::fmt::Result {
    let mut left = bits;
    let mut is_first = true;
    let mut write = |f: &mut std::fmt::Formatter<'_>, part: std::fmt::Arguments<'_>| {
        if !std::mem::replace(&mut is_first, false) {
            f.write_str(" | ")?;
        }
        f.write_fmt(part)
    };
    for &(flag, name) in names {
        if flag != 0 && left & flag == flag {
            left &= !flag;
            write(f, format_args!("{name}"))?;
        }
    }
    if left != 0 || bits == 0 {
        write(f, format_args!("{left:#x}"))?;
    }
    Ok(())
}
