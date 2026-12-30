use serde::Deserialize;

const PINNED: &str = include_str!("../data/release.json");

/// A build of Android, as it is downloaded.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(rename = "release")]
    pub name: String,
    pub url: String,
    pub sha256: String,
    /// How much is downloaded.
    pub bytes: u64,
    /// How much room it takes once it is there.
    pub unpacked_bytes: u64,
}

impl Release {
    /// The level of Android's interfaces, which decides what apps run.
    pub const SDK: i32 = 37;

    /// The one this version of Rikka works with.
    #[must_use]
    pub fn pinned() -> Self {
        serde_json::from_str(PINNED).expect("the pinned release is described well")
    }
}
