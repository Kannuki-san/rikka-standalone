use serde::{Deserialize, Serialize};

/// What the person chose for all apps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Whether apps hear of the start of the desktop, so that they can work
    /// before the person opens one.
    pub starts_with_desktop: bool,
}
