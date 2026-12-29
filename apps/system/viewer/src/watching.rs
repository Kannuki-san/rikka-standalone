use std::path::{Path, PathBuf};
use std::sync::Arc;

use rikka_app::Sender;
use rikka_sync::Mutex;
use rikka_watch::{ChangeKind, Event, Reach, Watcher};

use crate::viewer::Viewer;

#[derive(Debug)]
pub(crate) struct Watching {
    watcher: Option<Watcher>,
    watched: Arc<Mutex<PathBuf>>,
}

impl Watching {
    pub(crate) fn new(sender: Sender<Viewer>) -> Watching {
        let watched = Arc::new(Mutex::new(PathBuf::new()));
        let wanted = Arc::clone(&watched);
        let watcher = Watcher::spawn(move |event| {
            if is_written(&event, &wanted.lock()) {
                let _ = sender.send(Viewer::rewritten);
            }
        })
        .inspect_err(|error| tracing::warn!(%error, "changes of the shown file go unnoticed"))
        .ok();
        Watching { watcher, watched }
    }

    pub(crate) fn turn_to(&self, path: &Path) {
        let Some(watcher) = &self.watcher else {
            return;
        };
        let before = std::mem::replace(&mut *self.watched.lock(), path.to_path_buf());
        if before.parent() == path.parent() {
            return;
        }
        if let Some(folder) = before.parent() {
            watcher.unwatch(folder);
        }
        if let Some(folder) = path.parent()
            && let Err(error) = watcher.watch(folder, Reach::Contents)
        {
            tracing::warn!(%error, folder = %folder.display(), "failed to watch folder");
        }
    }
}

fn is_written(event: &Event, path: &Path) -> bool {
    match event {
        Event::Changed(change) => {
            change.path == path && matches!(change.kind, ChangeKind::Created | ChangeKind::Written)
        }
        Event::Lost => true,
    }
}
