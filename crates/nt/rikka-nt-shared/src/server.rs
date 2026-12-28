use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::OnceLock;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use rustix::time::Timespec;

use crate::descriptor::{self, Carried, Descriptor};
use crate::files::{self, Errand, Split};
use crate::heap::Private;
use crate::link;
use crate::lock::Mutex;

type Order = Box<dyn FnOnce(&mut Server) + Send>;

static LINK: OnceLock<Mutex<OwnedFd>> = OnceLock::new();

/// What the server tells whoever runs it.
pub trait Host {
    /// Another program asks something of the session.
    fn connected(&mut self, server: &mut Server, stream: UnixStream);

    /// A process has ended with a status of `waitpid`.
    fn left(&mut self, server: &mut Server, process: u32, status: i32);

    /// Whether the session goes on without any process.
    fn stays(&self) -> bool;

    /// When the host wants to be woken although nothing happened.
    fn alarm(&self) -> Option<Instant> {
        None
    }

    /// It is the time [`Self::alarm`] told.
    fn woken(&mut self) {}
}

struct Peer {
    link: OwnedFd,
    process: u32,
    life: OwnedFd,
}

/// The state of the server itself, which other processes never see.
pub struct Server {
    peers: Vec<Peer>,
}

/// Lets the server do something and waits for what comes of it.
pub fn on_server<T: Send + 'static>(
    job: impl FnOnce(&mut Server) -> T + Send + 'static,
) -> io::Result<T> {
    let link = LINK
        .get()
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))?;
    let (answer, order) = {
        let _shared = Private::leave();
        let answer = std::sync::Arc::new(Mutex::new(None));
        let to = answer.clone();
        let order: Order = Box::new(move |server: &mut Server| {
            let made = job(server);
            *to.lock() = Some(made);
        });
        (answer, Box::new(order))
    };
    let address = Box::into_raw(order) as u64;
    link::ask(&*link.lock(), &address.to_le_bytes(), None)?;
    let made = answer.lock().take();
    made.ok_or_else(|| io::ErrorKind::ConnectionReset.into())
}

impl Server {
    /// Prepares the calling process, which must have a single thread, to be
    /// the one all others split from.
    ///
    /// # Errors
    ///
    /// Fails when Linux lets it open no more files.
    pub fn new() -> io::Result<Self> {
        raise_file_limit();
        files::open()?;
        Ok(Self { peers: Vec::new() })
    }

    /// Makes a file every process can get from the server, even when nobody
    /// else is left.
    pub fn share(&mut self, file: OwnedFd) -> io::Result<Descriptor> {
        let _shared = Private::leave();
        let made = Descriptor::new(file);
        Errand::Keep(made.mark_kept()).run(Some(made.get()?))?;
        Ok(made)
    }

    /// Starts another process of the session, which runs `main` and returns
    /// from it never. What `main` holds belongs to the new process alone, and so
    /// do the files in `carried`.
    pub fn split(
        &mut self,
        carried: &[Carried],
        main: impl FnOnce() -> std::convert::Infallible,
    ) -> io::Result<u32> {
        let private = Private::enter();
        let (own, other) = link::pair()?;
        let files = Split::begin()?;
        let process = unsafe { libc::fork() };
        match process {
            -1 => Err(io::Error::last_os_error()),
            0 => {
                self.peers.clear();
                files.enter();
                drop(own);
                let _ = LINK.set(Mutex::new(other));
                drop(private);
                let _shared = Private::leave();
                match main() {}
            }
            process => {
                std::mem::forget(main);
                for file in carried {
                    file.give_to(process as u32);
                }
                files.finish()?;
                let id = Pid::from_raw(process).ok_or(io::ErrorKind::Other)?;
                self.peers.push(Peer {
                    link: own,
                    process: process as u32,
                    life: pidfd_open(id, PidfdFlags::empty())?,
                });
                Ok(process as u32)
            }
        }
    }

    fn answer(&mut self, link: BorrowedFd<'_>) -> io::Result<()> {
        let mut address = [0; 8];
        link::receive(link, &mut address)?;
        let order = u64::from_le_bytes(address) as *mut Order;
        let order = unsafe { Box::from_raw(order) };
        {
            let _shared = Private::leave();
            order(self);
        }
        link::answer(link, None)
    }

    /// Serves the session until it is over.
    pub fn serve(
        &mut self,
        listener: Option<&UnixListener>,
        host: &mut dyn Host,
    ) -> io::Result<()> {
        files::serve()?;
        while host.stays() || !self.peers.is_empty() {
            let (is_called, busy, gone) = {
                let _private = Private::enter();
                let mut files = Vec::new();
                for peer in &self.peers {
                    files.push(PollFd::new(&peer.link, PollFlags::IN));
                    files.push(PollFd::new(&peer.life, PollFlags::IN));
                }
                files.extend(listener.map(|listener| PollFd::new(listener, PollFlags::IN)));
                let left = host.alarm().map(|at| {
                    let left = at.saturating_duration_since(Instant::now());
                    Timespec {
                        tv_sec: left.as_secs() as i64,
                        tv_nsec: left.subsec_nanos().into(),
                    }
                });
                match poll(&mut files, left.as_ref()) {
                    Err(rustix::io::Errno::INTR) => continue,
                    polled => polled?,
                };
                let ready = |file: &PollFd<'_>| file.revents().contains(PollFlags::IN);
                let mut busy = Vec::new();
                let mut gone = Vec::new();
                for (peer, files) in self.peers.iter().zip(files.as_chunks::<2>().0) {
                    if ready(&files[0]) {
                        busy.push(peer.link.as_raw_fd());
                    }
                    if ready(&files[1]) {
                        gone.push(peer.process);
                    }
                }
                let is_called = listener.is_some() && files.last().is_some_and(ready);
                (is_called, busy, gone)
            };
            if host.alarm().is_some_and(|at| at <= Instant::now()) {
                let _shared = Private::leave();
                host.woken();
            }
            for link in busy {
                let link = unsafe { BorrowedFd::borrow_raw(link) };
                if let Err(error) = self.answer(link) {
                    tracing::debug!("process stopped talking: {error}");
                }
            }
            for process in gone {
                let mut status = 0;
                let _private = Private::enter();
                unsafe { libc::waitpid(process as i32, &raw mut status, 0) };
                self.peers.retain(|peer| peer.process != process);
                let _shared = Private::leave();
                descriptor::process_left(process);
                host.left(self, process, status);
            }
            if is_called
                && let Some(listener) = listener
                && let Ok((stream, _)) = listener.accept()
            {
                host.connected(self, stream);
            }
        }
        Ok(())
    }
}

impl std::fmt::Debug for Server {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Server").finish_non_exhaustive()
    }
}

fn raise_file_limit() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 {
            limit.rlim_cur = limit.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit);
        }
    }
}
