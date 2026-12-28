use std::collections::HashMap;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

use crate::evdev::Device;
use crate::pad::Pad;

const FOLDER: &str = "/dev/input";

/// Who made a gamepad and what it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub serial: String,
    pub vendor: u16,
    pub product: u16,
    pub version: u16,
    /// The device of Linux it is behind.
    pub node: PathBuf,
}

/// What happened to the gamepad with a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Arrived(u32, Identity, Pad),
    Changed(u32, Pad),
    Left(u32),
    /// All that were there from the start have arrived.
    Settled,
}

/// How strongly the motors of a gamepad are to turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rumble {
    pub number: u32,
    pub strong: u16,
    pub weak: u16,
}

/// The gamepads this user may read.
#[derive(Debug)]
pub struct Gamepads {
    folder: OwnedFd,
    all: HashMap<u32, Device>,
    last: u32,
}

impl Gamepads {
    /// Begins to look for gamepads.
    ///
    /// # Errors
    ///
    /// Fails when the folder of input devices cannot be watched.
    pub fn new() -> io::Result<Self> {
        let folder = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        let changes = WatchFlags::CREATE | WatchFlags::ATTRIB | WatchFlags::DELETE;
        inotify::add_watch(&folder, FOLDER, changes)?;
        Ok(Self {
            folder,
            all: HashMap::new(),
            last: 0,
        })
    }

    fn try_node(&mut self, node: &Path, tell: &mut impl FnMut(Event)) {
        let is_event = node
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("event"));
        if !is_event || self.all.values().any(|known| known.identity.node == node) {
            return;
        }
        match Device::open(node) {
            Ok(Some(device)) => {
                self.last += 1;
                tell(Event::Arrived(
                    self.last,
                    device.identity.clone(),
                    device.pad,
                ));
                self.all.insert(self.last, device);
            }
            Ok(None) => {}
            Err(error) => tracing::debug!(%error, ?node, "input device stays closed"),
        }
    }

    fn follow_folder(&mut self, tell: &mut impl FnMut(Event)) {
        let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
        let mut names = Vec::new();
        let mut events = inotify::Reader::new(&self.folder, &mut buffer);
        while let Ok(event) = events.next() {
            if !event.events().contains(ReadFlags::DELETE)
                && let Some(name) = event.file_name().and_then(|name| name.to_str().ok())
            {
                names.push(name.to_owned());
            }
        }
        for name in names {
            self.try_node(&Path::new(FOLDER).join(name), tell);
        }
    }

    /// Tells of everything that happens to gamepads for as long as `rumbles`,
    /// which is asked whenever `woken` can be read, answers.
    ///
    /// # Errors
    ///
    /// Fails when waiting for events does.
    pub fn run(
        mut self,
        woken: BorrowedFd<'_>,
        mut rumbles: impl FnMut() -> Option<Vec<Rumble>>,
        mut tell: impl FnMut(Event),
    ) -> io::Result<()> {
        const FIXED: usize = 2;
        for entry in std::fs::read_dir(FOLDER)?.flatten() {
            self.try_node(&entry.path(), &mut tell);
        }
        tell(Event::Settled);
        loop {
            let numbers: Vec<u32> = self.all.keys().copied().collect();
            let ready: Vec<bool> = {
                let devices = numbers.iter().map(|number| self.all[number].as_fd());
                let fixed = [woken, std::os::fd::AsFd::as_fd(&self.folder)];
                let mut waited: Vec<_> = fixed
                    .into_iter()
                    .chain(devices)
                    .map(|file| PollFd::from_borrowed_fd(file, PollFlags::IN))
                    .collect();
                match poll(&mut waited, None) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(error) => return Err(error.into()),
                }
                let is_ready = |file: &PollFd<'_>| !file.revents().is_empty();
                waited.iter().map(is_ready).collect()
            };
            for (number, _) in numbers.iter().zip(&ready[FIXED..]).filter(|(_, is)| **is) {
                let Some(device) = self.all.get_mut(number) else {
                    continue;
                };
                match device.read() {
                    Ok(true) => tell(Event::Changed(*number, device.pad)),
                    Ok(false) => {}
                    Err(_) => {
                        self.all.remove(number);
                        tell(Event::Left(*number));
                    }
                }
            }
            if ready[0] {
                let Some(rumbles) = rumbles() else {
                    return Ok(());
                };
                for rumble in rumbles {
                    if let Some(device) = self.all.get_mut(&rumble.number)
                        && let Err(error) = device.rumble(rumble.strong, rumble.weak)
                    {
                        tracing::debug!(%error, "gamepad does not rumble");
                    }
                }
            }
            if ready[1] {
                self.follow_folder(&mut tell);
            }
        }
    }
}
