use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rikka_archive::{ExtractOptions, LinkTargets};
use rikka_net::{CancelToken, Flow};

use crate::download::fetch;
use crate::error::{At, Error, Result};
use crate::home::lock;
use crate::{Home, Release};

const LOCK: &str = "install.lock";
const DRAFT: &str = ".draft";
const ARCHIVE: &str = ".tar.zst";

/// What is done at the moment to have a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Downloading,
    Unpacking,
}

/// How far a release is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    #[must_use]
    pub fn fraction(&self) -> f32 {
        (self.done as f64 / self.total.max(1) as f64) as f32
    }
}

pub(crate) fn clear(path: &Path) -> Result<()> {
    let removed = match path.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error).at(path),
        _ => Ok(()),
    }
}

impl Home {
    /// Downloads a release and takes it into use in place of older ones, unless
    /// it is there. A download that was broken off goes on where it ended.
    pub fn install(
        &self,
        release: &Release,
        cancel: &CancelToken,
        on_progress: impl Fn(Progress) + Clone + Send + 'static,
    ) -> Result<PathBuf> {
        if let Some(folder) = self.system(release) {
            return Ok(folder);
        }
        let _alone = lock(self.folder(), LOCK)?;
        if let Some(folder) = self.system(release) {
            return Ok(folder);
        }
        let releases = self.releases();
        fs::create_dir_all(&releases).at(&releases)?;
        self.check_space(release)?;
        let archive = releases.join(format!("{}{ARCHIVE}", release.name));
        if !archive.exists() {
            let (told, total) = (on_progress.clone(), release.bytes);
            fetch(
                &release.url,
                &archive,
                &release.sha256,
                cancel,
                move |progress| {
                    told(Progress {
                        stage: Stage::Downloading,
                        done: progress.transferred,
                        total: progress.total.unwrap_or(total),
                    });
                },
            )?;
        }

        let folder = releases.join(&release.name);
        let draft = releases.join(format!("{}{DRAFT}", release.name));
        clear(&draft)?;
        let options = ExtractOptions::new()
            .link_targets(LinkTargets::Verbatim)
            .timestamps(false)
            .on_progress(|progress| {
                on_progress(Progress {
                    stage: Stage::Unpacking,
                    done: progress.total_bytes,
                    total: progress.total_size,
                });
                match cancel.is_cancelled() {
                    true => Flow::Cancel,
                    false => Flow::Continue,
                }
            });
        let unpacked = rikka_archive::extract_with(&archive, &draft, options);
        if cancel.is_cancelled() {
            clear(&draft)?;
            return Err(Error::Cancelled);
        }
        unpacked.map_err(Error::Unpack)?;
        fs::rename(&draft, &folder).at(&folder)?;
        fs::remove_file(&archive).at(&archive)?;
        for older in fs::read_dir(&releases).at(&releases)?.flatten() {
            let path = older.path();
            if path != folder {
                clear(&path)?;
            }
        }
        Ok(folder)
    }

    fn check_space(&self, release: &Release) -> Result<()> {
        let releases = self.releases();
        let status = rustix::fs::statvfs(&releases)
            .map_err(io::Error::from)
            .at(&releases)?;
        let free = status.f_bavail * status.f_frsize;
        let needed = release.bytes + release.unpacked_bytes;
        match free < needed {
            true => Err(Error::Space { needed, free }),
            false => Ok(()),
        }
    }
}
