use rikka_android_binder::Error;

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    KeyNotFound = 7,
    InvalidKey = 4,
    PermissionDenied = 6,
    UnsupportedPurpose = -2,
    IncompatiblePurpose = -3,
    UnsupportedAlgorithm = -4,
    UnsupportedKeySize = -6,
    UnsupportedBlockMode = -7,
    UnsupportedPadding = -10,
    UnsupportedDigest = -12,
    InvalidInputLength = -21,
    VerificationFailed = -30,
    InvalidArgument = -38,
    InvalidNonce = -52,
    UnsupportedCurve = -61,
    ChallengeMissing = -63,
    CannotAttestIds = -66,
    NoSuchHardware = -68,
    Unimplemented = -100,
    Unknown = -1000,
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        Self::service_specific(refusal as i32, format!("{refusal:?}"))
    }
}
