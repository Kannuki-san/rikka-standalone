use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

use super::Request;
use crate::files::Attributes;
use crate::services::Fields;
use crate::session::Session;

mod filter {
    pub(super) const FILE_NAMES: u32 = 0x1;
    pub(super) const FOLDER_NAMES: u32 = 0x2;
    pub(super) const ATTRIBUTES: u32 = 0x4 | 0x40 | 0x100;
    pub(super) const CONTENTS: u32 = 0x8 | 0x10;
}

mod action {
    pub(super) const ADDED: u32 = 1;
    pub(super) const REMOVED: u32 = 2;
    pub(super) const MODIFIED: u32 = 3;
    pub(super) const OLD_NAME: u32 = 4;
    pub(super) const NEW_NAME: u32 = 5;
}

const REMEMBERED: usize = 4096;

#[derive(Debug)]
struct Change {
    action: u32,
    name: String,
}

#[derive(Debug, Default)]
struct State {
    changes: VecDeque<Change>,
    has_lost: bool,
    waiting: Option<Arc<Request>>,
}

#[derive(Debug)]
pub(crate) struct Watch {
    folder: PathBuf,
    filter: u32,
    covers_subtree: bool,
    is_extended: bool,
    state: Mutex<State>,
}

struct Place {
    watch: Weak<Watch>,
    prefix: String,
}

struct Watcher {
    queue: OwnedFd,
    places: Mutex<HashMap<i32, Vec<Place>>>,
}

fn watcher() -> Result<&'static Watcher, NtStatus> {
    static WATCHER: OnceLock<Option<Watcher>> = OnceLock::new();
    const NAME: &str = "rikka-nt-changes";
    let watcher = WATCHER.get_or_init(|| {
        let queue = inotify::init(CreateFlags::CLOEXEC).ok()?;
        rikka_nt_shared::spawn(std::thread::Builder::new().name(NAME.to_owned()), || {
            if let Ok(watcher) = watcher() {
                watcher.run();
            }
        })
        .ok()?;
        Some(Watcher {
            queue,
            places: Mutex::default(),
        })
    });
    watcher.as_ref().ok_or(NtStatus::INSUFFICIENT_RESOURCES)
}

impl Watcher {
    fn add(&self, watch: &Arc<Watch>, folder: &Path, prefix: &str) -> Result<(), NtStatus> {
        let mut flags = WatchFlags::ONLYDIR;
        if watch.filter & (filter::FILE_NAMES | filter::FOLDER_NAMES) != 0 || watch.covers_subtree {
            flags |= WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE;
        }
        if watch.filter & filter::CONTENTS != 0 {
            flags |= WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE;
        }
        if watch.filter & filter::ATTRIBUTES != 0 {
            flags |= WatchFlags::ATTRIB;
        }
        let flags = flags | WatchFlags::MASK_ADD;
        let number =
            inotify::add_watch(&self.queue, folder, flags).map_err(crate::files::refused)?;
        let place = Place {
            watch: Arc::downgrade(watch),
            prefix: prefix.to_owned(),
        };
        self.places.lock().entry(number).or_default().push(place);
        if watch.covers_subtree
            && let Ok(entries) = std::fs::read_dir(folder)
        {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let below = format!("{prefix}{}\\", entry.file_name().to_string_lossy());
                    let _ = self.add(watch, &entry.path(), &below);
                }
            }
        }
        Ok(())
    }

    fn run(&self) {
        let mut space = [MaybeUninit::uninit(); 0x4000];
        let mut events = inotify::Reader::new(&self.queue, &mut space);
        loop {
            match events.next() {
                Ok(event) => self.tell(event.wd(), event.events(), event.file_name()),
                Err(rustix::io::Errno::INTR) => {}
                Err(error) => {
                    tracing::error!("failed to follow changes of folders: {error}");
                    return;
                }
            }
        }
    }

    fn tell(&self, number: i32, flags: ReadFlags, name: Option<&CStr>) {
        let mut places = self.places.lock();
        if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
            for place in places.values().flatten() {
                if let Some(watch) = place.watch.upgrade() {
                    watch.lose();
                }
            }
            return;
        }
        if flags.contains(ReadFlags::IGNORED) {
            places.remove(&number);
            return;
        }
        let Some(known) = places.get_mut(&number) else {
            return;
        };
        known.retain(|place| place.watch.strong_count() > 0);
        if known.is_empty() {
            places.remove(&number);
            drop(places);
            let _ = inotify::remove_watch(&self.queue, number);
            return;
        }
        let told: Vec<_> = known
            .iter()
            .filter_map(|place| Some((place.watch.upgrade()?, place.prefix.clone())))
            .collect();
        drop(places);
        let Some(name) = name.map(CStr::to_string_lossy) else {
            return;
        };
        let is_folder = flags.contains(ReadFlags::ISDIR);
        for (watch, prefix) in told {
            let name = format!("{prefix}{name}");
            let appears = flags.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO);
            if is_folder && appears {
                let folder = watch.folder.join(name.replace('\\', "/"));
                if watch.covers_subtree {
                    let _ = self.add(&watch, &folder, &format!("{name}\\"));
                }
                if Session::current().volume.layers().was_there(&folder) {
                    continue;
                }
            }
            watch.note(flags, is_folder, name);
        }
    }
}

impl Watch {
    pub(crate) fn start(
        folder: PathBuf,
        filter: u32,
        covers_subtree: bool,
        is_extended: bool,
    ) -> Result<Arc<Self>, NtStatus> {
        let watch = Arc::new(Self {
            folder,
            filter,
            covers_subtree,
            is_extended,
            state: Mutex::default(),
        });
        let layers = Session::current().volume.layers();
        layers
            .bring_up(&watch.folder)
            .map_err(crate::files::refused)?;
        watcher()?.add(&watch, &layers.followed(&watch.folder), "")?;
        Ok(watch)
    }

    fn note(&self, flags: ReadFlags, is_folder: bool, name: String) {
        let names = if is_folder {
            filter::FOLDER_NAMES
        } else {
            filter::FILE_NAMES
        };
        let kinds = [
            (ReadFlags::CREATE, names, action::ADDED),
            (ReadFlags::DELETE, names, action::REMOVED),
            (ReadFlags::MOVED_FROM, names, action::OLD_NAME),
            (ReadFlags::MOVED_TO, names, action::NEW_NAME),
            (
                ReadFlags::MODIFY | ReadFlags::CLOSE_WRITE,
                filter::CONTENTS,
                action::MODIFIED,
            ),
            (ReadFlags::ATTRIB, filter::ATTRIBUTES, action::MODIFIED),
        ];
        let found = kinds
            .into_iter()
            .find(|(kind, filter, _)| flags.intersects(*kind) && self.filter & filter != 0);
        let Some((_, _, action)) = found else {
            return;
        };
        let mut state = self.state.lock();
        let repeats = state
            .changes
            .back()
            .is_some_and(|last| (last.action, &last.name) == (action, &name));
        if action == action::MODIFIED && repeats {
            return;
        }
        if state.changes.len() == REMEMBERED {
            state.has_lost = true;
        } else {
            state.changes.push_back(Change { action, name });
        }
        self.serve(&mut state);
    }

    fn lose(&self) {
        let mut state = self.state.lock();
        state.has_lost = true;
        self.serve(&mut state);
    }

    fn serve(&self, state: &mut State) {
        if state.changes.is_empty() && !state.has_lost {
            return;
        }
        let Some(request) = state.waiting.take() else {
            return;
        };
        if request.claim() {
            let (status, bytes) = self.collect(state, request.capacity());
            request.complete(status, &bytes);
        }
    }

    fn collect(&self, state: &mut State, capacity: usize) -> (NtStatus, Vec<u8>) {
        const TOO_MANY: NtStatus = NtStatus(0x0000_010c);
        let mut bytes: Vec<u8> = Vec::new();
        let mut last = None;
        for change in state.changes.drain(..) {
            let at = bytes.len().next_multiple_of(8);
            bytes.resize(at, 0);
            if let Some(last) = last.replace(at) {
                let next = (at - last) as u32;
                bytes[last..last + 4].copy_from_slice(&next.to_le_bytes());
            }
            bytes.extend(self.describe(&change));
        }
        if std::mem::take(&mut state.has_lost) || bytes.len() > capacity {
            return (TOO_MANY, Vec::new());
        }
        (NtStatus::SUCCESS, bytes)
    }

    fn describe(&self, change: &Change) -> Vec<u8> {
        let name: Vec<u16> = change.name.encode_utf16().collect();
        let mut fields = Fields::default().half(0).half(change.action);
        if self.is_extended {
            let path = self.folder.join(change.name.replace('\\', "/"));
            let known = Attributes::of_path(&path).ok();
            let time = |time: Option<i64>| time.unwrap_or_default() as u64;
            fields = fields
                .word(time(known.map(|known| known.created)))
                .word(time(known.map(|known| known.written)))
                .word(time(known.map(|known| known.changed)))
                .word(time(known.map(|known| known.accessed)))
                .word(known.map_or(0, |known| known.allocated))
                .word(known.map_or(0, |known| known.len))
                .half(known.map_or(0, |known| known.flags))
                .half(0)
                .word(known.map_or(0, |known| known.index))
                .word(0);
        }
        fields = fields.half(name.len() as u32 * 2);
        for unit in name {
            fields = fields.short(unit);
        }
        fields.into_bytes()
    }

    pub(crate) fn wait(&self, request: &Arc<Request>) {
        let mut state = self.state.lock();
        request.defer();
        state.waiting = Some(request.clone());
        self.serve(&mut state);
    }
}
