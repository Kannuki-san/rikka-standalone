use std::fs::{self, Permissions};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::AsFd as _;
use std::os::unix::fs::{PermissionsExt as _, chown};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use rikka_android_server::{Keeper, Start};

use crate::Outcome;
use crate::process::{Child, ChildSignals, ended_children};
use crate::system::Android;

const HEAR_THREAD: &str = "rikka-android-keeper";

/// One end of the way between the services and the first process.
#[derive(Debug)]
pub(crate) struct Channel(UnixStream);

pub(crate) fn channel() -> io::Result<(Channel, Channel)> {
    UnixStream::pair().map(|(one, other)| (Channel(one), Channel(other)))
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum Request {
    Start(Start),
    MakeFolder { path: String, user: u32, mode: u32 },
    RemoveFolder { path: String },
    Kill { process: i32 },
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum Message {
    /// Android's surroundings stand.
    Ready,
    /// What came of a request: a process or nothing, or the number of an error.
    Done(Result<i32, i32>),
    Ended(i32),
}

impl Channel {
    fn send(&self, message: &impl serde::Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        (&self.0).write_all(&line)
    }
}

/// Does what the services ask for as the first process, until they end.
pub(crate) fn keep(android: &Android, channel: &Channel, server: &Child) -> Outcome<u8> {
    let signals = ChildSignals::watch()?;
    let mut requests = BufReader::new(channel.0.try_clone()?);
    channel.send(&Message::Ready)?;
    loop {
        for (process, code) in ended_children() {
            if process == server.number() {
                return Ok(code);
            }
            channel.send(&Message::Ended(process))?;
        }
        if requests.buffer().is_empty() && !signals.wait_or_readable(channel.0.as_fd())? {
            continue;
        }
        let mut line = String::new();
        if requests.read_line(&mut line)? == 0 {
            return Ok(server.wait()?);
        }
        let done = perform(android, serde_json::from_str(&line)?);
        let done = done.map_err(|error| error.raw_os_error().unwrap_or(libc::EIO));
        channel.send(&Message::Done(done))?;
    }
}

fn perform(android: &Android, request: Request) -> io::Result<i32> {
    match request {
        Request::Start(start) => return Ok(android.start_program(&start)?.number()),
        Request::MakeFolder { path, user, mode } => {
            let folder = Path::new(&path);
            if let Some(parent) = folder.parent() {
                fs::create_dir_all(parent)?;
            }
            match fs::create_dir(folder) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
                _ => {}
            }
            fs::set_permissions(folder, Permissions::from_mode(mode))?;
            chown(folder, Some(user), Some(user))?;
        }
        Request::RemoveFolder { path } => match fs::remove_dir_all(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        },
        Request::Kill { process } => {
            if unsafe { libc::kill(process, libc::SIGKILL) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(0)
}

/// The first process, as the services reach it.
#[derive(Debug)]
pub(crate) struct RemoteKeeper(Mutex<Asking>);

#[derive(Debug)]
struct Asking {
    channel: Channel,
    answers: Receiver<Result<i32, i32>>,
}

impl RemoteKeeper {
    /// Waits until Android's surroundings stand. The processes that end are
    /// told from then on.
    pub(crate) fn connect(channel: Channel) -> io::Result<(Self, Receiver<i32>)> {
        let mut messages = BufReader::new(channel.0.try_clone()?);
        let mut line = String::new();
        messages.read_line(&mut line)?;
        let Message::Ready = serde_json::from_str(&line)? else {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        };
        let (answer, answers) = mpsc::channel();
        let (end, ends) = mpsc::channel();
        thread::Builder::new()
            .name(HEAR_THREAD.to_owned())
            .spawn(move || hear(messages, &answer, &end))?;
        Ok((Self(Mutex::new(Asking { channel, answers })), ends))
    }

    fn ask(&self, request: &Request) -> io::Result<i32> {
        let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
        let asking = self.0.lock().map_err(|_| gone())?;
        asking.channel.send(request)?;
        let answer = asking.answers.recv().map_err(|_| gone())?;
        answer.map_err(io::Error::from_raw_os_error)
    }
}

fn hear(messages: BufReader<UnixStream>, answer: &Sender<Result<i32, i32>>, end: &Sender<i32>) {
    for line in messages.lines().map_while(Result::ok) {
        let is_heard = match serde_json::from_str(&line) {
            Ok(Message::Done(result)) => answer.send(result).is_ok(),
            Ok(Message::Ended(process)) => end.send(process).is_ok(),
            Ok(Message::Ready) => true,
            Err(error) => {
                tracing::error!(%error, "first process sent something broken");
                false
            }
        };
        if !is_heard {
            return;
        }
    }
}

impl Keeper for RemoteKeeper {
    fn start(&self, start: Start) -> io::Result<i32> {
        self.ask(&Request::Start(start))
    }

    fn make_folder(&self, path: &str, user: u32, mode: u32) -> io::Result<()> {
        let path = path.to_owned();
        self.ask(&Request::MakeFolder { path, user, mode })
            .map(|_| ())
    }

    fn remove_folder(&self, path: &str) -> io::Result<()> {
        let path = path.to_owned();
        self.ask(&Request::RemoveFolder { path }).map(|_| ())
    }

    fn kill(&self, process: i32) -> io::Result<()> {
        self.ask(&Request::Kill { process }).map(|_| ())
    }
}
