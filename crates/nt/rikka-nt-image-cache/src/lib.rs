//! The folder of Windows images that were laid out once and are mapped from
//! then on. Images of an earlier layout, images nobody opened for a month and
//! the least recently used ones beyond a size limit go once a day.

use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const SWEPT: &str = "swept";
const DAY: Duration = Duration::from_hours(24);
const KEPT: Duration = Duration::from_hours(30 * 24);

/// What one version of the runtime keeps of its images.
#[derive(Debug)]
pub struct ImageCache {
    folder: PathBuf,
}

struct Stored {
    path: PathBuf,
    len: u64,
    age: Duration,
}

impl ImageCache {
    /// Opens the images laid out by version `layout` below `folder`, which hold at most about
    /// `limit` bytes. Images used within the last day stay whatever they take.
    pub fn open(folder: &Path, layout: u32, limit: u64) -> io::Result<Self> {
        let own = folder.join(format!("layout-{layout}"));
        fs::create_dir_all(&own)?;
        let swept = folder.join(SWEPT);
        let is_due = fs::metadata(&swept).map_or(true, |swept| age(&swept) > DAY);
        if is_due {
            File::create(&swept)?.set_modified(SystemTime::now())?;
            forget_others(folder, &own);
            forget_unused(&own, limit);
        }
        Ok(Self { folder: own })
    }

    /// Where the image called `name` is or belongs.
    pub fn place(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// Notes that an image was opened, so that it stays.
    pub fn note_use(&self, image: &File) {
        if image.metadata().is_ok_and(|metadata| age(&metadata) > DAY)
            && let Err(error) = image.set_modified(SystemTime::now())
        {
            tracing::debug!(%error, "failed to note use of image");
        }
    }
}

fn age(file: &Metadata) -> Duration {
    file.modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .unwrap_or_default()
}

fn stored(folder: &Path) -> Vec<Stored> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok().filter(Metadata::is_file)?;
            Some(Stored {
                path: entry.path(),
                len: metadata.len(),
                age: age(&metadata),
            })
        })
        .collect()
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        tracing::debug!(path = %path.display(), %error, "failed to remove old image");
    }
}

fn forget_others(folder: &Path, own: &Path) {
    let is_old = |image: &Stored| image.age > DAY;
    for image in stored(folder).iter().filter(|image| is_old(image)) {
        remove(&image.path);
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let other = entry.path();
        if other == own || !other.is_dir() {
            continue;
        }
        for image in stored(&other).iter().filter(|image| is_old(image)) {
            remove(&image.path);
        }
        let _ = fs::remove_dir(&other);
    }
}

fn forget_unused(own: &Path, limit: u64) {
    let mut images = stored(own);
    images.sort_unstable_by_key(|image| image.age);
    let mut held = 0u64;
    for image in images {
        held = held.saturating_add(image.len);
        if image.age > KEPT || (held > limit && image.age > DAY) {
            remove(&image.path);
        }
    }
}
