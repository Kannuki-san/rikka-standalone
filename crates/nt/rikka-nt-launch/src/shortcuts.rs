use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use rikka_nt_home::{Installation, is_shortcut};
use rikka_watch::{ChangeKind, Event, Reach, Watcher};

const SETTLED: Duration = Duration::from_millis(250);

enum Signal {
    Changed,
    Over,
}

struct Ending(Sender<Signal>);

impl Drop for Ending {
    fn drop(&mut self) {
        let _ = self.0.send(Signal::Over);
    }
}

#[derive(Clone)]
pub(crate) struct ShortcutFolders(Vec<(PathBuf, Reach)>);

fn nearest(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|above| above.is_dir())
}

impl ShortcutFolders {
    pub(crate) fn of(installation: &Installation) -> Self {
        let menus = installation.menus().into_iter();
        let desktops = installation.desktops().into_iter();
        let menus = menus.map(|folder| (folder, Reach::Tree));
        let desktops = desktops.map(|folder| (folder, Reach::Contents));
        Self(menus.chain(desktops).collect())
    }

    fn are_changed_by(&self, event: &Event) -> bool {
        let Event::Changed(change) = event else {
            return true;
        };
        if is_shortcut(&change.path) {
            return change.kind.alters_listing() || change.kind == ChangeKind::Written;
        }
        change.kind.alters_listing()
            && self.0.iter().any(|(folder, reach)| {
                folder.starts_with(&change.path)
                    || *reach == Reach::Tree && change.path.starts_with(folder)
            })
    }

    fn watch(&self, watcher: &Watcher) {
        for (folder, reach) in &self.0 {
            let mut watched = None;
            while let Some(present) = nearest(folder).filter(|present| watched != Some(*present)) {
                let reach = if present == folder {
                    *reach
                } else {
                    Reach::Entries
                };
                if let Err(error) = watcher.watch(present, reach) {
                    tracing::warn!(%error, "failed to watch shortcuts");
                }
                watched = Some(present);
            }
        }
    }

    fn follow(&self, watcher: &Watcher, signals: &Receiver<Signal>, changed: impl Fn()) {
        while let Ok(Signal::Changed) = signals.recv() {
            loop {
                match signals.recv_timeout(SETTLED) {
                    Ok(Signal::Changed) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Ok(Signal::Over) | Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            self.watch(watcher);
            changed();
        }
    }

    pub(crate) fn during<T>(&self, changed: impl Fn() + Send, work: impl FnOnce() -> T) -> T {
        let (sender, signals) = mpsc::channel();
        let ending = Ending(sender.clone());
        let folders = self.clone();
        let watcher = Watcher::spawn(move |event| {
            if folders.are_changed_by(&event) {
                let _ = sender.send(Signal::Changed);
            }
        });
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::warn!(%error, "shortcuts show only once the program ends");
                return work();
            }
        };
        let watcher = &watcher;
        self.watch(watcher);
        thread::scope(|scope| {
            let _ending = ending;
            scope.spawn(move || self.follow(watcher, &signals, changed));
            work()
        })
    }
}
