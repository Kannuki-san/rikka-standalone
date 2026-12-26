use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "log";

/// What programs wrote, the latest first.
#[must_use]
pub fn logs(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut logs: Vec<_> = entries
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|kind| kind == EXTENSION)
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    logs.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    logs.into_iter().map(|(_, path)| path).collect()
}

pub(crate) fn prune(folder: &Path, in_use: &HashSet<PathBuf>) {
    const KEPT: usize = 10;
    let ended = { logs(folder).into_iter() }.filter(|log| !in_use.contains(log));
    for path in ended.skip(KEPT) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::debug!(path = %path.display(), %error, "failed to remove old log");
        }
    }
}
