use std::fs;
use std::path::Path;

use rikka_xml::Element;

const FOLDERS: [&str; 2] = ["system/etc/compatconfig", "system_ext/etc/compatconfig"];
const CHANGE: &str = "compat-change";
const LARGEST: i32 = i32::MAX;

/// Something Android does otherwise than it used to, for apps that are written
/// with that in mind.
#[derive(Clone, Copy, Debug)]
struct Change {
    identity: i64,
    /// The first version an app has to be written for.
    since: i32,
}

/// Everything that changed in Android.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes(Vec<Change>);

impl Changes {
    pub(crate) fn load(android: &Path) -> Self {
        let files = FOLDERS
            .iter()
            .filter_map(|folder| fs::read_dir(android.join(folder)).ok());
        let mut changes = Vec::new();
        for file in files.flatten().flatten() {
            let Ok(text) = fs::read_to_string(file.path()) else {
                continue;
            };
            match rikka_xml::parse(&text) {
                Ok(root) => changes.extend(root.children_named(CHANGE).filter_map(change)),
                Err(error) => {
                    tracing::warn!(%error, file = ?file.path(), "failed to read what changed");
                }
            }
        }
        changes.sort_unstable_by_key(|change| change.identity);
        Self(changes)
    }

    /// The numbers of all that stays as it was for an app, in order.
    pub(crate) fn disabled_for(&self, target_sdk: i32) -> Vec<i64> {
        let disabled = self.0.iter().filter(|change| change.since > target_sdk);
        disabled.map(|change| change.identity).collect()
    }

    pub(crate) fn is_enabled(&self, identity: i64, target_sdk: i32) -> bool {
        let known = self
            .0
            .binary_search_by_key(&identity, |change| change.identity);
        known.is_err() || known.is_ok_and(|at| self.0[at].since <= target_sdk)
    }
}

fn change(element: &Element<'_>) -> Option<Change> {
    let number = |name| element.attribute(name)?.parse::<i32>().ok();
    let since = match element.attribute("disabled") {
        Some("true") => LARGEST,
        _ => number("enableSinceTargetSdk")
            .or_else(|| Some(number("enableAfterTargetSdk")? + 1))
            .unwrap_or(0),
    };
    Some(Change {
        identity: element.attribute("id")?.parse().ok()?,
        since,
    })
}
