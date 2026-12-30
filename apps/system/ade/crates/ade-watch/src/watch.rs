use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use rikka_watch::{Change, ChangeKind, Event, Reach, Watcher};

use crate::sink::Sink;

const MAX_DELAY_INTERVALS: u32 = 8;

enum Command {
    Changed(Change),
    Lost,
    SetFolders(BTreeSet<PathBuf>),
    Stop,
}

pub struct Watch {
    commands: Option<Sender<Command>>,
}

impl Watch {
    #[must_use]
    pub fn disabled() -> Watch {
        Watch { commands: None }
    }

    #[must_use]
    pub fn new(quiet: Duration, sink: Sink) -> Watch {
        let (commands, receiver) = mpsc::channel();
        let watcher = match start_watcher(commands.clone()) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::warn!(%error, "failed to start file watcher");
                return Watch::disabled();
            }
        };

        let spawned = std::thread::Builder::new()
            .name("rikka-ade-watch".to_owned())
            .spawn(move || run(watcher, &receiver, quiet, &sink));
        match spawned {
            Ok(_) => Watch {
                commands: Some(commands),
            },
            Err(error) => {
                tracing::warn!(%error, "failed to start file watcher");
                Watch::disabled()
            }
        }
    }

    pub fn set_folders(&mut self, folders: BTreeSet<PathBuf>) {
        if let Some(commands) = self.commands.as_ref() {
            let _ = commands.send(Command::SetFolders(folders));
        }
    }
}

fn start_watcher(commands: Sender<Command>) -> rikka_watch::Result<Watcher> {
    Watcher::spawn(move |event| {
        let command = match event {
            Event::Changed(change) => Command::Changed(change),
            Event::Lost => Command::Lost,
        };
        let _ = commands.send(command);
    })
}

fn run(watcher: Watcher, receiver: &Receiver<Command>, quiet: Duration, sink: &Sink) {
    let mut folders = Folders::new(watcher);
    let mut changed_folders: BTreeSet<PathBuf> = BTreeSet::new();
    let mut deadline: Option<Instant> = None;

    loop {
        let commands = match deadline {
            None => match receiver.recv() {
                Ok(commands) => Some(commands),
                Err(_) => return,
            },
            Some(deadline) => {
                let left = deadline.saturating_duration_since(Instant::now());
                match receiver.recv_timeout(quiet.min(left)) {
                    Ok(commands) => Some(commands),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };

        match commands {
            Some(Command::Changed(change)) => {
                if change.kind == ChangeKind::Removed {
                    folders.disarm(&change.path);
                }
                changed_folders.extend(folders.touched(&change.path));
                if !changed_folders.is_empty() {
                    deadline.get_or_insert_with(|| Instant::now() + quiet * MAX_DELAY_INTERVALS);
                }
                continue;
            }
            Some(Command::Lost) => {
                if !folders.wanted.is_empty() {
                    changed_folders.extend(folders.wanted.iter().cloned());
                    deadline.get_or_insert_with(|| Instant::now() + quiet * MAX_DELAY_INTERVALS);
                }
                continue;
            }
            Some(Command::SetFolders(wanted)) => {
                folders.want(wanted);
                continue;
            }
            Some(Command::Stop) => return,
            None => {}
        }

        deadline = None;
        let mut changed = std::mem::take(&mut changed_folders);
        if !changed.is_empty() {
            changed.extend(folders.arm());
            sink(changed);
        }
    }
}

struct Folders {
    watcher: Watcher,
    wanted: BTreeSet<PathBuf>,
    armed: BTreeSet<PathBuf>,
}

impl Folders {
    fn new(watcher: Watcher) -> Folders {
        Folders {
            watcher,
            wanted: BTreeSet::new(),
            armed: BTreeSet::new(),
        }
    }

    fn want(&mut self, wanted: BTreeSet<PathBuf>) {
        for stale in self.armed.difference(&wanted) {
            self.watcher.unwatch(stale);
        }
        self.armed.retain(|folder| wanted.contains(folder));
        self.wanted = wanted;
        self.arm();
    }

    fn arm(&mut self) -> BTreeSet<PathBuf> {
        let armed: BTreeSet<PathBuf> = self
            .wanted
            .difference(&self.armed)
            .filter(|folder| match self.watcher.watch(folder, Reach::Contents) {
                Ok(()) => true,
                Err(error) => {
                    tracing::debug!(%error, path = %folder.display(), "failed to watch folder");
                    false
                }
            })
            .cloned()
            .collect();
        self.armed.extend(armed.iter().cloned());
        armed
    }

    fn disarm(&mut self, folder: &Path) {
        if self.armed.remove(folder) {
            self.watcher.unwatch(folder);
        }
    }

    fn touched(&self, path: &Path) -> impl Iterator<Item = PathBuf> {
        [path]
            .into_iter()
            .chain(path.parent())
            .filter(|folder| self.wanted.contains(*folder))
            .map(Path::to_owned)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(commands) = self.commands.as_ref() {
            let _ = commands.send(Command::Stop);
        }
    }
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("live", &self.commands.is_some())
            .finish_non_exhaustive()
    }
}
