use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_file_edit::History;

use crate::change_set::ChangeSet;
use crate::command::Command;
use crate::tree::{State, Tree};
use crate::trees::{reached, store};

static STARTED: AtomicU64 = AtomicU64::new(0);

/// Whether the conversation waits for a command. Only what it waits for is put back on a rewind:
/// a command in the background runs beside the person, whose own changes cannot be told from its.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Awaited,
    Background,
}

/// A command under way, from [`begin`](Tracking::begin) to [`finish`](Tracking::finish). Every
/// call reads the disk, so none belongs on a thread that must not block.
#[derive(Debug)]
pub struct Tracking {
    id: u64,
    folder: PathBuf,
    trees: Vec<Arc<Tree>>,
}

impl Tracking {
    /// Looks at the working trees `command` can change from `folder`, just before it starts.
    /// `history` keeps the files it changes as they were.
    #[must_use]
    pub fn begin(
        folder: &Path,
        command: &str,
        standing: Standing,
        history: Option<&History>,
    ) -> Tracking {
        let id = STARTED.fetch_add(1, Ordering::Relaxed);
        let text: Arc<str> = Arc::from(command);
        let trees = store().map_or_else(Vec::new, |store| {
            reached(folder, command)
                .into_iter()
                .filter(|(tree, origin)| {
                    let command = Command::new(id, Arc::clone(&text), standing, history);
                    tree.begin(origin.as_ref(), &store, command)
                })
                .map(|(tree, _)| tree)
                .collect()
        });
        Tracking {
            id,
            folder: folder.to_owned(),
            trees,
        }
    }

    /// Lets the command go on in the background, and tells what it changed until now, or `None`
    /// when that cannot be told.
    #[must_use]
    pub fn send_to_background(&self) -> Option<ChangeSet> {
        self.gather(|state, named| {
            state.observe(None);
            state.set_standing(self.id, Standing::Background);
            state.changes_of(self.id, named)
        })
    }

    /// Tells what the command, which has just ended, changed, or `None` when that cannot be told.
    #[must_use]
    pub fn finish(mut self) -> Option<ChangeSet> {
        let changes = self.gather(|state, named| {
            state.observe(Some(self.id));
            let changes = state.changes_of(self.id, named);
            state.end(self.id);
            changes
        });
        self.trees.clear();
        changes
    }

    fn gather(
        &self,
        tell: impl Fn(&mut State, &dyn Fn(&Path) -> String) -> Option<ChangeSet>,
    ) -> Option<ChangeSet> {
        let named = |path: &Path| {
            path.strip_prefix(&self.folder)
                .unwrap_or(path)
                .display()
                .to_string()
        };
        let mut gathered = ChangeSet::default();
        let mut is_told = !self.trees.is_empty();
        for tree in &self.trees {
            match tell(&mut tree.lock(), &named) {
                Some(changes) => gathered.join(changes),
                None => is_told = false,
            }
        }
        is_told.then_some(gathered)
    }
}

impl Drop for Tracking {
    fn drop(&mut self) {
        for tree in &self.trees {
            tree.lock().end(self.id);
        }
    }
}
