use std::fmt;

/// The version of the driver as NVIDIA counts it, 62085 for 620.85.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverVersion(pub u32);

impl DriverVersion {
    /// The version in the one Windows shows, whose last five digits it is:
    /// 32.0.16.2085 is 620.85.
    #[must_use]
    pub fn from_windows([_, _, third, fourth]: [u16; 4]) -> Self {
        Self(u32::from(third) % 10 * 10_000 + u32::from(fourth))
    }

    /// The name of the branch the driver was built from.
    #[must_use]
    pub fn branch(self) -> String {
        format!("r{}_{:02}", self.0 / 100, self.0 % 100)
    }
}

impl fmt::Display for DriverVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{:02}", self.0 / 100, self.0 % 100)
    }
}
