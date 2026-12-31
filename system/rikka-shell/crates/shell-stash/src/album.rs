use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rikka_format::numbered_names;

use crate::offered::Picture;

const KEPT_AFTER_LEAVING: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Debug)]
pub(crate) struct Album {
    folder: PathBuf,
}

impl Album {
    pub(crate) fn new(folder: PathBuf) -> Album {
        Album { folder }
    }

    pub(crate) fn save(&self, picture: &Picture) -> io::Result<PathBuf> {
        rikka_dirs::ensure(&self.folder).map_err(io::Error::other)?;
        let candidates = numbered_names(&picture.name).map(|name| self.folder.join(name));
        let (path, mut file) = rikka_fs::create_unused(candidates)?;
        match file.write_all(&picture.bytes) {
            Ok(()) => Ok(path),
            Err(error) => {
                drop(std::fs::remove_file(&path));
                Err(error)
            }
        }
    }

    pub(crate) fn leave(&self, path: &Path) {
        if self.owns(path)
            && let Err(error) = rikka_fs::set_modified(path, SystemTime::now())
        {
            tracing::debug!("failed to mark `{}` as taken: {error}", path.display());
        }
    }

    pub(crate) fn discard(&self, path: &Path) {
        if self.owns(path)
            && let Err(error) = rikka_trash::trash(path)
        {
            tracing::warn!("failed to trash `{}`: {error}", path.display());
        }
    }

    pub(crate) fn sweep(&self, is_held: impl Fn(&Path) -> bool) {
        let Ok(kept) = std::fs::read_dir(&self.folder) else {
            return;
        };
        let now = SystemTime::now();
        for entry in kept.flatten() {
            let left_long_ago = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|left| {
                    now.duration_since(left)
                        .is_ok_and(|since| since > KEPT_AFTER_LEAVING)
                });
            if left_long_ago && !is_held(&entry.path()) {
                self.discard(&entry.path());
            }
        }
    }

    fn owns(&self, path: &Path) -> bool {
        path.parent() == Some(&*self.folder)
    }
}
