use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::{FromRawFd as _, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::thread;

use rikka_android_home::Home;

use crate::protocol::Answer;
use crate::{App, Request, Result};

pub(crate) const LIST: &str = "apps.json";
pub(crate) const LISTENER_OPTION: &str = "--listens";
pub(crate) const LISTENER_FILE: RawFd = 3;
const THREAD: &str = "rikka-android-session";
const REQUEST_THREAD: &str = "rikka-android-request";

/// The end of the session that answers.
#[derive(Debug)]
pub struct Service {
    home: Home,
    listener: UnixListener,
}

impl Service {
    /// The option the program of the session is started with when it is handed
    /// its socket.
    pub const LISTENER_OPTION: &'static str = LISTENER_OPTION;

    /// Takes over the socket the one who started this process has made.
    ///
    /// # Safety
    ///
    /// The process was started with [`Self::LISTENER_OPTION`], and nothing else
    /// has taken the socket.
    #[must_use]
    pub unsafe fn handed(home: Home) -> Self {
        let listener = unsafe {
            libc::fcntl(LISTENER_FILE, libc::F_SETFD, libc::FD_CLOEXEC);
            UnixListener::from_raw_fd(LISTENER_FILE)
        };
        Self { home, listener }
    }

    /// Makes the socket.
    pub fn bind(home: Home) -> Result<Self> {
        let _alone = home.lock_session()?;
        let socket = home.socket();
        if UnixStream::connect(&socket).is_ok() {
            return Err(io::Error::from(io::ErrorKind::AddrInUse).into());
        }
        match fs::remove_file(&socket) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        let listener = UnixListener::bind(&socket)?;
        Ok(Self { home, listener })
    }

    /// Answers requests from now on, each on a thread of its own.
    pub fn serve<F>(&self, answer: F) -> io::Result<()>
    where
        F: Fn(Request) -> std::result::Result<serde_json::Value, String> + Send + Sync + 'static,
    {
        let listener = self.listener.try_clone()?;
        let answer = Arc::new(answer);
        let hear = move || {
            for stream in listener.incoming() {
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(error) => {
                        tracing::error!(%error, "session hears no more requests");
                        return;
                    }
                };
                let answer = Arc::clone(&answer);
                let served = thread::Builder::new()
                    .name(REQUEST_THREAD.to_owned())
                    .spawn(move || {
                        if let Err(error) = respond(&stream, &*answer) {
                            tracing::warn!(%error, "failed to answer request");
                        }
                    });
                if let Err(error) = served {
                    tracing::error!(%error, "failed to answer request");
                }
            }
        };
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(hear)
            .map(|_| ())
    }

    /// Keeps which apps there are for those who only look.
    pub fn list(home: &Home, apps: &[App]) -> io::Result<()> {
        rikka_fs::replace(home.folder().join(LIST), serde_json::to_vec(apps)?)
    }

    /// Lets others start a new session, unless `is_needed` once nobody can ask
    /// for anything any more. Tells whether it is over.
    pub fn end(&self, is_needed: impl FnOnce() -> bool) -> Result<bool> {
        let _alone = self.home.lock_session()?;
        if is_needed() {
            return Ok(false);
        }
        fs::remove_file(self.home.socket())?;
        Ok(true)
    }
}

fn respond(
    stream: &UnixStream,
    answer: &impl Fn(Request) -> std::result::Result<serde_json::Value, String>,
) -> io::Result<()> {
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let answer: Answer = serde_json::from_str(&line)
        .map_err(|error| error.to_string())
        .and_then(answer);
    let mut bytes = serde_json::to_vec(&answer)?;
    bytes.push(b'\n');
    (&mut &*stream).write_all(&bytes)
}
