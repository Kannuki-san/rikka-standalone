use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::sync::atomic::AtomicU64;
use std::sync::{MutexGuard, OnceLock, PoisonError};

use rustix::event::epoll;

use crate::descriptor::{self, Key};
use crate::heap::Private;
use crate::link;
use crate::lock::Mutex;

const ERRAND_LEN: usize = 9;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Errand {
    Keep(Key),
    Fetch(Key),
    Forget,
}

struct Shelf {
    kept: HashMap<Key, OwnedFd>,
    links: HashMap<RawFd, OwnedFd>,
    calls: OwnedFd,
    seen: AtomicU64,
}

static SHELF: std::sync::Mutex<Option<Shelf>> = std::sync::Mutex::new(None);

static LINK: OnceLock<Mutex<OwnedFd>> = OnceLock::new();

fn shelf() -> MutexGuard<'static, Option<Shelf>> {
    SHELF.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Errand {
    fn to_bytes(self) -> [u8; ERRAND_LEN] {
        let (kind, key) = match self {
            Self::Keep(key) => (0, key.to_bytes()),
            Self::Fetch(key) => (1, key.to_bytes()),
            Self::Forget => (2, [0; 8]),
        };
        let mut bytes = [kind; ERRAND_LEN];
        bytes[1..].copy_from_slice(&key);
        bytes
    }

    fn from_bytes([kind, key @ ..]: [u8; ERRAND_LEN]) -> Self {
        match kind {
            0 => Self::Keep(Key::from_bytes(key)),
            1 => Self::Fetch(Key::from_bytes(key)),
            _ => Self::Forget,
        }
    }

    pub(crate) fn run(self, file: Option<BorrowedFd<'_>>) -> io::Result<Option<OwnedFd>> {
        if let Some(link) = LINK.get() {
            return link::ask(&*link.lock(), &self.to_bytes(), file);
        }
        let file = file.map(|file| file.try_clone_to_owned()).transpose()?;
        let mut shelf = shelf();
        let shelf = shelf.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        Ok(shelf.run(self, file))
    }
}

impl Shelf {
    fn run(&mut self, errand: Errand, file: Option<OwnedFd>) -> Option<OwnedFd> {
        let _private = Private::enter();
        match errand {
            Errand::Keep(key) => {
                if let Some(file) = file {
                    self.kept.insert(key, file);
                }
                None
            }
            Errand::Fetch(key) => self.kept.get(&key)?.try_clone().ok(),
            Errand::Forget => {
                descriptor::for_dropped(&self.seen, |key| {
                    self.kept.remove(&key);
                });
                descriptor::catch_up();
                None
            }
        }
    }

    fn answer(&mut self, link: RawFd) {
        let Some(from) = self.links.get(&link).map(OwnedFd::as_fd) else {
            return;
        };
        let from = unsafe { BorrowedFd::borrow_raw(from.as_raw_fd()) };
        let mut errand = [0; ERRAND_LEN];
        let answered = link::receive(from, &mut errand).and_then(|file| {
            let file = self.run(Errand::from_bytes(errand), file);
            link::answer(from, file.as_ref())
        });
        if answered.is_err() {
            let _ = epoll::delete(&self.calls, from);
            self.links.remove(&link);
        }
    }

    fn connect(&mut self, link: OwnedFd) -> io::Result<()> {
        let number = link.as_raw_fd();
        let data = epoll::EventData::new_u64(number as u64);
        epoll::add(&self.calls, &link, data, epoll::EventFlags::IN)?;
        self.links.insert(number, link);
        Ok(())
    }
}

pub(crate) fn open() -> io::Result<()> {
    let _private = Private::enter();
    *shelf() = Some(Shelf {
        kept: HashMap::new(),
        links: HashMap::new(),
        calls: epoll::create(epoll::CreateFlags::CLOEXEC)?,
        seen: AtomicU64::new(0),
    });
    Ok(())
}

pub(crate) fn serve() -> io::Result<()> {
    const NAME: &str = "rikka-nt-shelf";
    let calls = {
        let shelf = shelf();
        let shelf = shelf.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        unsafe { BorrowedFd::borrow_raw(shelf.calls.as_raw_fd()) }
    };
    crate::spawn(
        std::thread::Builder::new().name(NAME.to_owned()),
        move || {
            if let Err(error) = hand_out(calls) {
                tracing::error!("failed to hand out files: {error}");
            }
        },
    )?;
    Ok(())
}

fn hand_out(calls: BorrowedFd<'_>) -> io::Result<()> {
    const MOST_AT_ONCE: usize = 16;
    let none = epoll::Event {
        flags: epoll::EventFlags::empty(),
        data: epoll::EventData::new_u64(0),
    };
    let mut events = [none; MOST_AT_ONCE];
    loop {
        let count = match epoll::wait(calls, &mut events, None) {
            Err(rustix::io::Errno::INTR) => continue,
            count => count?,
        };
        for event in &events[..count] {
            let link = event.data.u64() as RawFd;
            if let Some(shelf) = shelf().as_mut() {
                shelf.answer(link);
            }
        }
    }
}

pub(crate) struct Split {
    shelf: MutexGuard<'static, Option<Shelf>>,
    own: OwnedFd,
    other: OwnedFd,
}

impl Split {
    pub(crate) fn begin() -> io::Result<Self> {
        let (own, other) = link::pair()?;
        Ok(Self {
            shelf: shelf(),
            own,
            other,
        })
    }

    pub(crate) fn enter(mut self) {
        *self.shelf = None;
        let _ = LINK.set(Mutex::new(self.other));
    }

    pub(crate) fn finish(mut self) -> io::Result<()> {
        let shelf = self.shelf.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        shelf.connect(self.own)
    }
}
