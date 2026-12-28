use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use rikka_android_binder::Binder;
use rikka_android_content::Remote;
use rikka_watch::{Event, Reach, Watcher};

use crate::System;
use crate::storage::SHARED_FOLDER;

pub(crate) const AUTHORITY: &str = "media";
const THREAD: &str = "rikka-android-media";
const VOLUME: &str = "external_primary";
const SCAN_VOLUME: &str = "scan_volume";
const SCAN_FILE: &str = "scan_file";
/// How long the files of the person have to be left alone before they are
/// looked at.
const QUIET: Duration = Duration::from_millis(700);
/// More changes than this are not looked at one by one.
const MOST_FILES: usize = 64;

/// What keeps the media apps are told of the same as the files that are there.
#[derive(Debug)]
pub(crate) struct MediaWatch {
    pub(crate) process: i32,
    _watcher: Option<Watcher>,
}

enum Look {
    Everywhere,
    At(PathBuf),
}

impl System {
    /// Lets the provider of media find what the person has, now and whenever
    /// that changes.
    pub(crate) fn media_began(self: &Arc<Self>, process: i32, provider: Binder) {
        let (look, looks) = mpsc::channel();
        let Some(folders) = self.shared_folders.get().cloned() else {
            return;
        };
        let watched: Vec<_> = folders
            .tops()
            .map(|top| folders.real(top.as_ref()))
            .collect();
        let watcher = Watcher::spawn(move |event| {
            let next = match event {
                Event::Changed(change) => folders.shared(&change.path).map(Look::At),
                Event::Lost => Some(Look::Everywhere),
            };
            if let Some(next) = next {
                let _ = look.send(next);
            }
        });
        let watcher = watcher
            .inspect_err(|error| tracing::warn!(%error, "failed to watch media"))
            .ok();
        for folder in watched {
            let watching = watcher
                .as_ref()
                .map(|watcher| watcher.watch(&folder, Reach::Tree));
            if let Some(Err(error)) = watching {
                tracing::warn!(%error, ?folder, "failed to watch media");
            }
        }
        *self.media.lock() = Some(MediaWatch {
            process,
            _watcher: watcher,
        });
        let system = Arc::downgrade(self);
        let begun = thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || follow(&system, &Remote(provider), &looks));
        if let Err(error) = begun {
            tracing::error!(%error, "failed to look for media");
        }
    }

    pub(crate) fn media_ended(&self, process: i32) {
        let mut media = self.media.lock();
        let ended = media.take_if(|media| media.process == process);
        drop(media);
        drop(ended);
    }
}

fn follow(system: &Weak<System>, provider: &Remote, looks: &Receiver<Look>) {
    scan(provider, SCAN_VOLUME, VOLUME);
    while let Ok(first) = looks.recv() {
        let mut files = BTreeSet::new();
        let mut is_everywhere = false;
        let mut next = Some(first);
        while let Some(look) = next {
            match look {
                Look::Everywhere => is_everywhere = true,
                Look::At(path) => {
                    files.insert(path);
                }
            }
            next = match looks.recv_timeout(QUIET) {
                Ok(look) => Some(look),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
        if system.strong_count() == 0 {
            return;
        }
        if is_everywhere || files.len() > MOST_FILES {
            scan(provider, SCAN_VOLUME, VOLUME);
            continue;
        }
        for file in files {
            let path = format!("{SHARED_FOLDER}/{}", file.display());
            scan(provider, SCAN_FILE, &path);
        }
    }
}

fn scan(provider: &Remote, method: &str, what: &str) {
    if let Err(error) = provider.call(AUTHORITY, method, Some(what), None) {
        tracing::warn!(%error, what, "failed to look for media");
    }
}
