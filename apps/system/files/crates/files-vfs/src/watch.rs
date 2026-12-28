use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::Location;
use rikka_watch::{Event, Reach, Watcher};

use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Listing { at: Location },
    Entry { at: Location },
}

pub type WatchSink = Arc<dyn Fn(Change) + Send + Sync>;

const ARMING: &str = "rikka-files-watch";

#[derive(Debug)]
pub struct Watch {
    _watcher: Option<Arc<Watcher>>,
}

impl Watch {
    #[must_use]
    pub fn inert() -> Self {
        Self { _watcher: None }
    }

    pub(crate) fn directory(path: &Path, at: &Location, sink: WatchSink) -> Result<Self> {
        let here = at.clone();
        let watcher = Watcher::spawn(move |event| sink(classify(event, &here)))
            .map_err(|error| watch_failed(error, at))?;
        watcher
            .watch(path, Reach::Contents)
            .map_err(|error| watch_failed(error, at))?;

        Ok(Self {
            _watcher: Some(Arc::new(watcher)),
        })
    }

    pub(crate) fn listing(
        folders: impl FnOnce() -> Vec<PathBuf> + Send + 'static,
        at: &Location,
        sink: WatchSink,
    ) -> Result<Self> {
        let here = at.clone();
        let report = move || sink(Change::Listing { at: here.clone() });
        let armed = report.clone();
        let watcher =
            Arc::new(Watcher::spawn(move |_| report()).map_err(|error| watch_failed(error, at))?);
        let arming = Arc::downgrade(&watcher);
        std::thread::Builder::new()
            .name(ARMING.to_owned())
            .spawn(move || {
                let folders = folders();
                let Some(watcher) = arming.upgrade() else {
                    return;
                };
                for folder in folders {
                    if let Err(error) = watcher.watch(&folder, Reach::Contents) {
                        tracing::warn!(%error, folder = %folder.display(), "cannot watch folder");
                    }
                }
                armed();
            })
            .map_err(|error| Error::from_io(&error, at))?;
        Ok(Self {
            _watcher: Some(watcher),
        })
    }
}

fn classify(event: Event, at: &Location) -> Change {
    match event {
        Event::Changed(change) if !change.kind.alters_listing() => Change::Entry {
            at: Location::from_path(change.path),
        },
        Event::Changed(_) | Event::Lost => Change::Listing { at: at.clone() },
    }
}

fn watch_failed(error: rikka_watch::Error, at: &Location) -> Error {
    match error {
        rikka_watch::Error::NotFound(_) => Error::NotFound { at: at.clone() },
        rikka_watch::Error::Watch { source, .. } => Error::from_io(&source, at),
        other => Error::Other {
            at: at.clone(),
            message: other.to_string(),
        },
    }
}
