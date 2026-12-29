use std::ffi::{CStr, c_char};

use super::{Extension, ExtensionProperties};

const WORD: usize = u64::BITS as usize;
const WORDS: usize = Extension::ALL.len().div_ceil(WORD);

macro_rules! extensions {
    ($($variant:ident = $name:literal,)*) => {
        /// An extension these bindings have the types and commands of.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum Extension {
            $(
                #[doc = concat!("`", stringify!($name), "`")]
                $variant,
            )*
        }

        impl Extension {
            /// Every one of them, in the order of their names.
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            #[must_use]
            pub const fn name(self) -> &'static CStr {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

pub(crate) use extensions;

impl Extension {
    /// The extension of a name, unless these bindings do not have it.
    #[must_use]
    pub fn from_name(name: &CStr) -> Option<Self> {
        let at = Self::ALL.binary_search_by(|extension| extension.name().cmp(name));
        at.ok().map(|at| Self::ALL[at])
    }
}

/// Which extensions something offers or turns on.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ExtensionSet([u64; WORDS]);

impl ExtensionSet {
    #[must_use]
    pub const fn new() -> Self {
        Self([0; WORDS])
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::new()
    }

    #[must_use]
    pub const fn contains(&self, extension: Extension) -> bool {
        let at = extension as usize;
        self.0[at / WORD] & (1 << (at % WORD)) != 0
    }

    #[must_use]
    pub fn contains_all(&self, extensions: &[Extension]) -> bool {
        extensions.iter().all(|extension| self.contains(*extension))
    }

    pub const fn insert(&mut self, extension: Extension) {
        let at = extension as usize;
        self.0[at / WORD] |= 1 << (at % WORD);
    }

    pub fn iter(&self) -> impl Iterator<Item = Extension> + use<> {
        let set = *self;
        let all = Extension::ALL.iter().copied();
        all.filter(move |extension| set.contains(*extension))
    }

    /// The names as instances and devices are asked for extensions.
    #[must_use]
    pub fn names(&self) -> Vec<*const c_char> {
        self.iter()
            .map(|extension| extension.name().as_ptr())
            .collect()
    }
}

impl Extend<Extension> for ExtensionSet {
    fn extend<I: IntoIterator<Item = Extension>>(&mut self, extensions: I) {
        for extension in extensions {
            self.insert(extension);
        }
    }
}

impl FromIterator<Extension> for ExtensionSet {
    fn from_iter<I: IntoIterator<Item = Extension>>(extensions: I) -> Self {
        let mut set = Self::new();
        set.extend(extensions);
        set
    }
}

impl From<&[ExtensionProperties]> for ExtensionSet {
    /// What a driver lists, as far as these bindings have it.
    fn from(properties: &[ExtensionProperties]) -> Self {
        let names = properties.iter().map(ExtensionProperties::extension_name);
        names.filter_map(Extension::from_name).collect()
    }
}

impl std::fmt::Debug for ExtensionSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}
