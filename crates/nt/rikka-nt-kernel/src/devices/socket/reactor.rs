use std::collections::{BTreeMap, HashMap};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;
use rustix::event::epoll::{self, CreateFlags, EventData, EventFlags};
use rustix::event::{EventfdFlags, eventfd};

use super::{Poll, Socket};

const WAKE: u64 = 0;

#[derive(Default)]
struct Watched {
    sockets: HashMap<u64, Weak<Socket>>,
    due: BTreeMap<(Instant, u64), Weak<Poll>>,
}

pub(super) struct Reactor {
    events: OwnedFd,
    wake: OwnedFd,
    watched: Mutex<Watched>,
}

pub(super) fn current() -> Result<&'static Reactor, NtStatus> {
    static REACTOR: OnceLock<Option<Reactor>> = OnceLock::new();
    const NAME: &str = "rikka-nt-sockets";
    let reactor = REACTOR.get_or_init(|| {
        let events = epoll::create(CreateFlags::CLOEXEC).ok()?;
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok()?;
        epoll::add(&events, &wake, EventData::new_u64(WAKE), EventFlags::IN).ok()?;
        rikka_nt_shared::spawn(std::thread::Builder::new().name(NAME.to_owned()), || {
            if let Ok(reactor) = current() {
                reactor.run();
            }
        })
        .ok()?;
        Some(Reactor {
            events,
            wake,
            watched: Mutex::default(),
        })
    });
    reactor.as_ref().ok_or(NtStatus::INSUFFICIENT_RESOURCES)
}

impl Reactor {
    pub(super) fn arm(&self, socket: &Arc<Socket>, wanted: EventFlags) {
        let Ok(file) = socket.file.get() else {
            return;
        };
        let data = EventData::new_u64(socket.number);
        let flags = wanted | EventFlags::ONESHOT;
        let mut watched = self.watched.lock();
        let is_known = watched
            .sockets
            .insert(socket.number, Arc::downgrade(socket))
            .is_some();
        let armed = if is_known {
            epoll::modify(&self.events, file, data, flags)
                .or_else(|_| epoll::add(&self.events, file, data, flags))
        } else {
            epoll::add(&self.events, file, data, flags)
                .or_else(|_| epoll::modify(&self.events, file, data, flags))
        };
        if let Err(error) = armed {
            tracing::warn!("failed to watch socket: {error}");
        }
    }

    pub(super) fn forget(&self, socket: &Socket) {
        self.watched.lock().sockets.remove(&socket.number);
        if let Ok(file) = socket.file.get() {
            let _ = epoll::delete(&self.events, file);
        }
    }

    pub(super) fn end_at(&self, end: Instant, poll: &Arc<Poll>) {
        let place = (end, poll.number);
        let mut watched = self.watched.lock();
        let is_first = { watched.due.first_key_value() }.is_none_or(|(first, _)| place < *first);
        watched.due.insert(place, Arc::downgrade(poll));
        drop(watched);
        if is_first {
            let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
        }
    }

    pub(super) fn forget_poll(&self, end: Instant, number: u64) {
        self.watched.lock().due.remove(&(end, number));
    }

    fn end_polls(&self) -> Option<Duration> {
        loop {
            let mut watched = self.watched.lock();
            let first = watched.due.first_entry()?;
            let left = first.key().0.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Some(left);
            }
            let poll = first.remove();
            drop(watched);
            if let Some(poll) = poll.upgrade() {
                poll.end();
            }
        }
    }

    fn run(&self) {
        const AT_ONCE: usize = 64;
        let mut events = Vec::with_capacity(AT_ONCE);
        loop {
            let limit = self.end_polls().map(|left| rustix::time::Timespec {
                tv_sec: left.as_secs() as i64,
                tv_nsec: left.subsec_nanos().into(),
            });
            events.clear();
            let space = rustix::buffer::spare_capacity(&mut events);
            match epoll::wait(&self.events, space, limit.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => {
                    tracing::error!("failed to watch sockets: {error}");
                    return;
                }
            }
            for event in &events {
                let number = event.data.u64();
                if number == WAKE {
                    let mut count = [0; 8];
                    let _ = rustix::io::read(self.wake.as_fd(), &mut count);
                    continue;
                }
                let socket = self
                    .watched
                    .lock()
                    .sockets
                    .get(&number)
                    .and_then(Weak::upgrade);
                if let Some(socket) = socket {
                    socket.advance();
                }
            }
        }
    }
}
