use rikka_nt_abi::NtStatus;

/// What a method answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HResult(pub u32);

impl HResult {
    pub const OK: Self = Self(0);
    pub const FALSE: Self = Self(1);
    pub const NOT_IMPLEMENTED: Self = Self(0x8000_4001);
    pub const NO_INTERFACE: Self = Self(0x8000_4002);
    pub const POINTER: Self = Self(0x8000_4003);
    pub const FAILED: Self = Self(0x8000_4005);
    pub const CLASS_NOT_AVAILABLE: Self = Self(0x8004_0111);
    pub const NO_AGGREGATION: Self = Self(0x8004_0110);
    pub const ACCESS_DENIED: Self = Self(0x8007_0005);
    pub const OUT_OF_MEMORY: Self = Self(0x8007_000e);
    pub const INVALID_ARGUMENT: Self = Self(0x8007_0057);
    pub const NOT_FOUND: Self = Self(0x8007_0490);

    #[must_use]
    pub const fn is_failure(self) -> bool {
        self.0 >> 31 != 0
    }
}

impl From<NtStatus> for HResult {
    fn from(status: NtStatus) -> Self {
        match status {
            NtStatus::ACCESS_VIOLATION => Self::POINTER,
            NtStatus::NO_MEMORY => Self::OUT_OF_MEMORY,
            _ => {
                tracing::debug!(%status, "method failed");
                Self::FAILED
            }
        }
    }
}

/// What became of a method.
pub type Outcome<T = HResult> = Result<T, HResult>;

/// The answer of a method for the program.
#[must_use]
pub fn status_of(outcome: Outcome) -> u32 {
    match outcome {
        Ok(result) | Err(result) => result.0,
    }
}
