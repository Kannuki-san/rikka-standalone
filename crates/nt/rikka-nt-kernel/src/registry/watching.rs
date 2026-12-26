use std::sync::{Arc, Weak};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Mutex, OnceLock};

use super::{Key, folded};
use crate::io::{Completion, Progress, Request};

pub(crate) const NOTIFY_ENUM_DIR: NtStatus = NtStatus(0x10c);
const NOTIFY_CLEANUP: NtStatus = NtStatus(0x10b);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Kind {
    Subkeys = 1,
    Values = 4,
    Security = 8,
}

#[derive(Debug, Default)]
struct Waiting {
    requests: Vec<Arc<Request>>,
    has_missed: bool,
}

#[derive(Debug)]
pub(crate) struct Watch {
    paths: Vec<String>,
    covers_subtree: bool,
    kinds: u32,
    pub(crate) completion: Arc<Completion>,
    waiting: Mutex<Waiting>,
}

pub(crate) type WatchPlace = Arc<OnceLock<Watch>>;

impl Watch {
    fn is_about(&self, path: &str, kind: Kind) -> bool {
        self.kinds & kind as u32 != 0
            && self.paths.iter().any(|watched| {
                path.strip_prefix(watched.as_str()).is_some_and(|rest| {
                    rest.is_empty() || self.covers_subtree && rest.starts_with('\\')
                })
            })
    }

    pub(crate) fn wait(&self, request: &Arc<Request>) -> Progress {
        let mut waiting = self.waiting.lock();
        if std::mem::take(&mut waiting.has_missed) {
            return Progress::Done {
                status: NOTIFY_ENUM_DIR,
                bytes: Vec::new(),
            };
        }
        request.defer();
        waiting.requests.push(request.clone());
        Progress::Pending
    }

    fn tell(&self) {
        let requests = {
            let mut waiting = self.waiting.lock();
            waiting.has_missed = waiting.requests.is_empty();
            std::mem::take(&mut waiting.requests)
        };
        complete(requests, NOTIFY_ENUM_DIR);
    }

    fn end(&self) {
        let requests = std::mem::take(&mut self.waiting.lock().requests);
        complete(requests, NOTIFY_CLEANUP);
    }
}

fn complete(requests: Vec<Arc<Request>>, status: NtStatus) {
    for request in requests {
        request.finish(Ok(Progress::Done {
            status,
            bytes: Vec::new(),
        }));
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.end();
    }
}

#[derive(Debug, Default)]
pub(super) struct Watches(Mutex<Vec<Weak<OnceLock<Watch>>>>);

impl Watches {
    pub(super) fn begin(
        &self,
        place: &WatchPlace,
        keys: &[&Key],
        covers_subtree: bool,
        kinds: u32,
    ) {
        let watch = Watch {
            paths: keys.iter().map(|key| folded(&key.path)).collect(),
            covers_subtree,
            kinds,
            completion: Arc::default(),
            waiting: Mutex::default(),
        };
        if place.set(watch).is_ok() {
            self.0.lock().push(Arc::downgrade(place));
        }
    }

    fn select(&self, is_wanted: impl Fn(&Watch) -> bool) -> Vec<WatchPlace> {
        let mut watches = self.0.lock();
        watches.retain(|place| place.strong_count() > 0);
        let known = watches.iter().filter_map(Weak::upgrade);
        known
            .filter(|place| place.get().is_some_and(&is_wanted))
            .collect()
    }

    pub(super) fn changed(&self, path: &str, kind: Kind) {
        let path = folded(path);
        for place in self.select(|watch| watch.is_about(&path, kind)) {
            if let Some(watch) = place.get() {
                watch.tell();
            }
        }
    }

    pub(super) fn deleted(&self, path: &str) {
        let path = folded(path);
        for place in self.select(|watch| watch.paths.first() == Some(&path)) {
            if let Some(watch) = place.get() {
                watch.end();
            }
        }
    }
}
