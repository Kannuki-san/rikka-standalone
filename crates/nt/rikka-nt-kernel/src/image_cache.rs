use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const LAYOUT: &str = "layout-1";
const SWEPT: &str = "swept";
const DAY: Duration = Duration::from_hours(24);
const KEPT: Duration = Duration::from_hours(30 * 24);

fn is_older(file: &fs::Metadata, age: Duration) -> bool {
    file.modified()
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|elapsed| elapsed > age))
}

pub(crate) fn note_use(image: &File) {
    if image
        .metadata()
        .is_ok_and(|metadata| is_older(&metadata, DAY))
        && let Err(error) = image.set_modified(SystemTime::now())
    {
        tracing::debug!(%error, "failed to note use of image");
    }
}

fn sweep(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let path = entry.path();
        if metadata.is_dir() {
            sweep(&path);
            let _ = fs::remove_dir(&path);
        } else if is_older(&metadata, KEPT)
            && let Err(error) = fs::remove_file(&path)
        {
            tracing::debug!(path = %path.display(), %error, "failed to remove old image");
        }
    }
}

pub(crate) fn prepare(folder: &Path) -> io::Result<PathBuf> {
    let own = folder.join(LAYOUT);
    fs::create_dir_all(&own)?;
    let swept = folder.join(SWEPT);
    let is_due = fs::metadata(&swept).map_or(true, |swept| is_older(&swept, DAY));
    if is_due {
        File::create(&swept)?.set_modified(SystemTime::now())?;
        sweep(folder);
        fs::create_dir_all(&own)?;
    }
    Ok(own)
}
