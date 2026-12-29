use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use rikka_fs::Stamp;
use rikka_image_edit::{Imaging, Picture};
use rikka_sync::Mutex;
use rikka_video_project::MediaId;

use crate::supply::{FrameState, IDLE, Listener};

#[derive(Clone, Debug, Default)]
enum Reading {
    #[default]
    Begun,
    Read(Picture),
    Failed,
}

struct Still {
    media: MediaId,
    path: PathBuf,
    stamp: Option<Stamp>,
    reading: Arc<Mutex<Reading>>,
    /// What the file held before it was written again, shown until the new picture is read.
    earlier: Option<Picture>,
    used: Instant,
    in_use: bool,
}

/// Still pictures, each read once on a thread of its own and again when its file changed.
pub(crate) struct Stills {
    imaging: Imaging,
    held: Vec<Still>,
}

impl Stills {
    pub(crate) fn new(imaging: Imaging) -> Stills {
        Stills {
            imaging,
            held: Vec::new(),
        }
    }

    pub(crate) fn begin(&mut self, wake: Option<&Listener>, is_new_round: bool) {
        for still in &mut self.held {
            still.in_use = false;
            if !is_new_round {
                continue;
            }
            let now = stamp(&still.path);
            if now != still.stamp {
                if let Reading::Read(picture) = &*still.reading.lock() {
                    still.earlier = Some(picture.clone());
                }
                still.stamp = now;
                still.reading = read(&self.imaging, &still.path, wake);
            }
        }
    }

    pub(crate) fn fetch(
        &mut self,
        media: MediaId,
        path: &Path,
        wake: Option<&Listener>,
        now: Instant,
    ) -> FrameState {
        let at = match self.held.iter().position(|still| still.path == path) {
            Some(at) => at,
            None => {
                self.held.push(Still {
                    media,
                    path: path.to_owned(),
                    stamp: stamp(path),
                    reading: read(&self.imaging, path, wake),
                    earlier: None,
                    used: now,
                    in_use: true,
                });
                self.held.len() - 1
            }
        };
        let still = &mut self.held[at];
        still.in_use = true;
        still.used = now;
        let reading = still.reading.lock().clone();
        match (reading, &still.earlier) {
            (Reading::Read(picture), _) => {
                still.earlier = None;
                FrameState::Exact(picture)
            }
            (Reading::Begun, Some(earlier)) => FrameState::Near(earlier.clone()),
            (Reading::Begun, None) => FrameState::Waiting,
            (Reading::Failed, _) => FrameState::Offline,
        }
    }

    pub(crate) fn end(&mut self, now: Instant) {
        self.held
            .retain(|still| still.in_use || now.saturating_duration_since(still.used) < IDLE);
    }

    pub(crate) fn offline(&self) -> impl Iterator<Item = MediaId> {
        self.held
            .iter()
            .filter(|still| still.in_use && matches!(*still.reading.lock(), Reading::Failed))
            .map(|still| still.media)
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    Stamp::of(path).ok().flatten()
}

fn read(imaging: &Imaging, path: &Path, wake: Option<&Listener>) -> Arc<Mutex<Reading>> {
    let reading: Arc<Mutex<Reading>> = Arc::default();
    let (told, imaging, file) = (Arc::clone(&reading), imaging.clone(), path.to_owned());
    let wake = wake.cloned();
    let spawned = std::thread::Builder::new()
        .name("rikka-video-still".to_owned())
        .spawn(move || {
            let picture = rikka_still::read(&file)
                .map_err(|error| error.to_string())
                .and_then(|image| imaging.picture(&image).map_err(|error| error.to_string()));
            *told.lock() = match picture {
                Ok(picture) => Reading::Read(picture),
                Err(reason) => {
                    tracing::warn!(reason, path = %file.display(), "cannot read still picture");
                    Reading::Failed
                }
            };
            if let Some(wake) = wake {
                wake();
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "cannot start reading still picture");
        *reading.lock() = Reading::Failed;
    }
    reading
}
