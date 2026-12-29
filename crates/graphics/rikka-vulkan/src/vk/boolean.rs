/// A truth value as Vulkan stores it.
#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bool32(u32);

pub const TRUE: Bool32 = Bool32(1);
pub const FALSE: Bool32 = Bool32(0);

impl Bool32 {
    #[must_use]
    pub const fn from_bool(value: bool) -> Self {
        Self(value as u32)
    }

    #[must_use]
    pub const fn get(self) -> bool {
        self.0 != 0
    }
}

impl From<bool> for Bool32 {
    fn from(value: bool) -> Self {
        Self::from_bool(value)
    }
}

impl From<Bool32> for bool {
    fn from(value: Bool32) -> Self {
        value.get()
    }
}

impl std::fmt::Debug for Bool32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}
