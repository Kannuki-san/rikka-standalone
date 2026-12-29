use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ade_git::{Blob, Difference, Error, Repo, Result, Shadow};
use rikka_file_edit::{Change, Snapshot};
use rikka_sync::{Mutex, MutexGuard};

use crate::change_set::ChangeSet;
use crate::command::{Command, author};
use crate::segment::{self, Segment};
use crate::tracking::Standing;

const AT_ONCE: usize = 64;
const MOST_FAILURES: usize = 3;

#[derive(Debug)]
pub(crate) struct Tree {
    root: PathBuf,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    shadow: Option<Shadow>,
    running: Vec<Command>,
    failures: usize,
}

impl Tree {
    pub(crate) fn new(root: PathBuf) -> Tree {
        Tree {
            root,
            state: Mutex::new(State::default()),
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock()
    }

    pub(crate) fn begin(&self, origin: Option<&Repo>, store: &Path, command: Command) -> bool {
        let mut state = self.lock();
        if state.failures >= MOST_FAILURES {
            return false;
        }
        if state.running.is_empty() {
            state.shadow = state.shadow.take().filter(|shadow| shadow.is_from(origin));
            if let Some(shadow) = &mut state.shadow
                && shadow.is_overgrown()
                && let Err(error) = shadow.start_over()
            {
                state.give_up(&error);
            }
        }
        match state.shadow {
            Some(_) => state.observe(None),
            None => match Shadow::open(&self.root, origin, store) {
                Ok(shadow) => state.shadow = Some(shadow),
                Err(error) => state.give_up(&error),
            },
        }
        if !self.root.is_dir() {
            state.failures = 0;
        }
        if state.shadow.is_none() {
            return false;
        }
        state.failures = 0;
        state.running.push(command);
        true
    }
}

impl State {
    pub(crate) fn is_watched(&self) -> bool {
        self.shadow.is_some() && !self.running.is_empty()
    }

    pub(crate) fn observe(&mut self, ending: Option<u64>) {
        let Some(differences) = self.look() else {
            return;
        };
        let mut authored: HashMap<usize, Vec<Difference>> = HashMap::new();
        for difference in differences {
            if let Some(at) = author(&self.running, ending, &difference) {
                authored.entry(at).or_default().push(difference);
            }
        }
        for (at, differences) in authored {
            self.record(at, &differences);
            let segments = &mut self.running[at].segments;
            for difference in differences {
                segment::extend(segments, difference);
            }
        }
        for command in &mut self.running {
            if let Some(history) = &command.history {
                command.checkpoint = history.checkpoint();
            }
        }
    }

    pub(crate) fn overlook(&mut self) {
        let _known = self.look();
    }

    pub(crate) fn set_standing(&mut self, id: u64, standing: Standing) {
        if let Some(command) = self.running.iter_mut().find(|command| command.id == id) {
            command.standing = standing;
        }
    }

    pub(crate) fn changes_of(&self, id: u64, named: &dyn Fn(&Path) -> String) -> Option<ChangeSet> {
        let command = self
            .running
            .iter()
            .find(|command| command.id == id && !command.lost)?;
        self.compare(self.shadow.as_ref()?, &command.segments, named)
            .inspect_err(|error| {
                tracing::warn!(%error, "failed to read what a command changed");
            })
            .ok()
    }

    pub(crate) fn end(&mut self, id: u64) {
        self.running.retain(|command| command.id != id);
    }

    fn look(&mut self) -> Option<Vec<Difference>> {
        match self.shadow.as_mut()?.observe() {
            Ok(differences) => Some(differences),
            Err(error) => {
                self.give_up(&error);
                None
            }
        }
    }

    fn give_up(&mut self, error: &Error) {
        tracing::warn!(%error, "failed to tell what commands change");
        self.shadow = None;
        for command in &mut self.running {
            command.segments.clear();
            command.lost = true;
        }
        self.failures = match error {
            Error::TooLarge(_) | Error::TooSlow(_) => MOST_FAILURES,
            _ => self.failures + 1,
        };
    }

    fn record(&self, at: usize, differences: &[Difference]) {
        let command = &self.running[at];
        let (Some(shadow), Some(history), Standing::Awaited) =
            (&self.shadow, &command.history, command.standing)
        else {
            return;
        };
        for some in differences.chunks(AT_ONCE) {
            let recorded = shadow
                .contents(some.iter().filter_map(|it| it.before.as_ref()))
                .map_err(|error| error.to_string())
                .and_then(|contents| {
                    let paths: Vec<(PathBuf, Option<&Blob>)> = some
                        .iter()
                        .flat_map(|it| {
                            let moved = it
                                .from
                                .as_ref()
                                .map(|_| (shadow.root().join(&it.path), None));
                            let from = it.from.as_ref().unwrap_or(&it.path);
                            let before = (shadow.root().join(from), it.before.as_ref());
                            std::iter::once(before).chain(moved)
                        })
                        .collect();
                    let changed = paths.iter().map(|(path, before)| {
                        let before = before.and_then(|blob| {
                            Some(Snapshot {
                                bytes: contents.get(blob.oid())?,
                                executable: blob.is_executable(),
                            })
                        });
                        (path.as_path(), before)
                    });
                    history
                        .record_at(command.checkpoint, changed)
                        .map_err(|error| error.to_string())
                });
            if let Err(error) = recorded {
                tracing::warn!(%error, "failed to keep files as they were before a command");
            }
        }
    }

    fn compare(
        &self,
        shadow: &Shadow,
        segments: &[Segment],
        named: &dyn Fn(&Path) -> String,
    ) -> Result<ChangeSet> {
        let mut changes = ChangeSet::default();
        for some in segments.chunks(AT_ONCE) {
            let blobs = some
                .iter()
                .flat_map(|segment| segment.before.iter().chain(&segment.after));
            let contents = shadow.contents(blobs)?;
            let bytes = |blob: &Option<Blob>| {
                blob.as_ref()
                    .and_then(|blob| contents.get(blob.oid()))
                    .map(Vec::as_slice)
            };
            for segment in some {
                let name = |path: &Path| named(&shadow.root().join(path));
                let change = Change::between(
                    name(&segment.path),
                    bytes(&segment.before),
                    bytes(&segment.after),
                );
                changes.add(match segment.from == segment.path {
                    true => change,
                    false => change.moved_from(name(&segment.from)),
                });
            }
        }
        Ok(changes)
    }
}
