use std::fs::{self, DirEntry};
use std::path::Path;
use std::time::{Duration, SystemTime};

const LONGEST_UNUSED: Duration = Duration::from_hours(24 * 60);

fn entries(folder: &Path) -> impl Iterator<Item = DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}

fn is_unused(file: &DirEntry, now: SystemTime) -> bool {
    let used = file.metadata().and_then(|told| told.modified());
    used.is_ok_and(|used| {
        now.duration_since(used)
            .is_ok_and(|age| age > LONGEST_UNUSED)
    })
}

fn remove_unused(files: impl Iterator<Item = DirEntry>, now: SystemTime) {
    for file in files.filter(|file| is_unused(file, now)) {
        if let Err(error) = fs::remove_file(file.path()) {
            tracing::warn!("failed to forget unused shaders: {error}");
        }
    }
}

pub(crate) fn forget_unused(folder: &Path, now: SystemTime) {
    let (drivers, lists): (Vec<_>, Vec<_>) =
        entries(folder).partition(|entry| entry.path().is_dir());
    remove_unused(lists.into_iter(), now);
    for driver in drivers {
        let driver = driver.path();
        remove_unused(entries(&driver), now);
        if entries(&driver).next().is_none() {
            let _ = fs::remove_dir(&driver);
        }
    }
}
