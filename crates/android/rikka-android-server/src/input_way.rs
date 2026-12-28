use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::Arc;
use std::thread;

use rikka_sync::Mutex;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags, recv, send};

const THREAD: &str = "rikka-android-input";
/// How long an app may take nothing before what it was to get is given up.
const PATIENCE: Timespec = Timespec {
    tv_sec: 10,
    tv_nsec: 0,
};
const LONGEST_ANSWER: usize = 256;

/// The way input takes to a window of an app. What the app cannot take yet
/// waits, in order.
#[derive(Clone, Debug)]
pub(crate) struct InputWay(Arc<Way>);

#[derive(Debug)]
struct Way {
    socket: OwnedFd,
    waiting: Mutex<VecDeque<Vec<u8>>>,
}

impl InputWay {
    pub(crate) fn new(socket: OwnedFd) -> Self {
        Self(Arc::new(Way {
            socket,
            waiting: Mutex::default(),
        }))
    }

    pub(crate) fn give(&self, message: Vec<u8>) {
        self.0.take_answers();
        let mut waiting = self.0.waiting.lock();
        if !waiting.is_empty() {
            return waiting.push_back(message);
        }
        match self.0.send(&message) {
            Ok(()) => {}
            Err(Errno::AGAIN) => {
                waiting.push_back(message);
                drop(waiting);
                let way = Arc::clone(&self.0);
                let begun = thread::Builder::new()
                    .name(THREAD.to_owned())
                    .spawn(move || way.catch_up());
                if let Err(error) = begun {
                    tracing::error!(%error, "failed to hand input on");
                }
            }
            Err(error) => tracing::debug!(%error, "app takes no input"),
        }
    }
}

impl Way {
    fn send(&self, message: &[u8]) -> Result<(), Errno> {
        let flags = SendFlags::DONTWAIT | SendFlags::NOSIGNAL;
        send(&self.socket, message, flags).map(|_| ())
    }

    fn take_answers(&self) {
        let mut answer = [0; LONGEST_ANSWER];
        while recv(&self.socket, &mut answer[..], RecvFlags::DONTWAIT).is_ok_and(|(len, _)| len > 0)
        {
        }
    }

    fn catch_up(&self) {
        loop {
            if let Err(error) = self.wait() {
                tracing::warn!(%error, "app takes no input any more");
                return self.waiting.lock().clear();
            }
            self.take_answers();
            let mut waiting = self.waiting.lock();
            while let Some(message) = waiting.front() {
                match self.send(message) {
                    Err(Errno::AGAIN) => break,
                    Ok(()) => {}
                    Err(error) => {
                        tracing::debug!(%error, "app takes no input");
                        return waiting.clear();
                    }
                }
                waiting.pop_front();
            }
            if waiting.is_empty() {
                return;
            }
        }
    }

    /// Waits until the app has taken something.
    fn wait(&self) -> io::Result<()> {
        let events = PollFlags::IN | PollFlags::OUT;
        let mut files = [PollFd::from_borrowed_fd(self.socket.as_fd(), events)];
        match poll(&mut files, Some(&PATIENCE))? {
            0 => Err(io::ErrorKind::TimedOut.into()),
            _ if files[0]
                .revents()
                .intersects(PollFlags::HUP | PollFlags::ERR) =>
            {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            _ => Ok(()),
        }
    }
}
