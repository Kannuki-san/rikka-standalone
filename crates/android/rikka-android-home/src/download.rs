use std::fs::{self, File};
use std::path::{Path, PathBuf};

use rikka_net::{CancelToken, Checksum, Flow, Overwrite, Progress, blocking};

use crate::Home;
use crate::error::{At as _, Error, Result};
use crate::home::lock;
use crate::install::clear;

const LOCK: &str = "downloads.lock";
const FOLDER: &str = "downloads";

/// A folder for files that are only needed until they are installed. It belongs
/// to one process at a time, and is gone with everything in it once this is
/// dropped.
#[derive(Debug)]
pub struct Downloads {
    folder: PathBuf,
    _alone: File,
}

impl Downloads {
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        let _ = clear(&self.folder);
    }
}

impl Home {
    /// An empty folder for downloads, once no other process uses it.
    pub fn downloads(&self) -> Result<Downloads> {
        let alone = lock(self.folder(), LOCK)?;
        let folder = self.folder().join(FOLDER);
        clear(&folder)?;
        fs::create_dir(&folder).at(&folder)?;
        Ok(Downloads {
            folder,
            _alone: alone,
        })
    }
}

pub(crate) fn fetch(
    url: &str,
    to: &Path,
    sha256: &str,
    cancel: &CancelToken,
    on_progress: impl Fn(&Progress) + Send + 'static,
) -> Result<()> {
    let transfer = blocking::Client::default()
        .download(url, to)
        .checksum(Checksum::sha256(sha256).map_err(Error::Download)?)
        .overwrite(Overwrite::Replace)
        .resume(true)
        .cancel_token(cancel.clone())
        .on_progress(move |progress| {
            on_progress(&progress);
            Flow::Continue
        })
        .spawn();
    match transfer.join() {
        Ok(_) => Ok(()),
        Err(_) if cancel.is_cancelled() => Err(Error::Cancelled),
        Err(error) => Err(Error::Download(error)),
    }
}
