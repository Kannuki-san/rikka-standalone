use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Weak};
use std::thread;

use rikka_android_keyboard::Modifiers;
use rikka_sync::Mutex;
use rustix::event::epoll::{self, CreateFlags, EventData, EventFlags};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags, recv, send};

use crate::System;
use crate::input::Press;

const THREAD: &str = "rikka-android-input";
const ANSWERS_THREAD: &str = "rikka-android-answers";
const PATIENCE: Timespec = Timespec {
    tv_sec: 10,
    tv_nsec: 0,
};
const LONGEST_ANSWER: usize = 256;
const MOST_ANSWERS: usize = 16;
const FINISHED: u32 = 2;
const ESCAPE: i32 = 111;
const BACK: i32 = 4;

#[derive(Clone, Debug)]
pub(crate) struct InputWay(Arc<Way>);

#[derive(Debug)]
struct Way {
    socket: OwnedFd,
    waiting: Mutex<VecDeque<Vec<u8>>>,
    keys: Mutex<Keys>,
}

#[derive(Debug, Default)]
struct Keys {
    asked: BTreeMap<u32, Press>,
    replaced: BTreeMap<i32, i32>,
}

#[derive(Debug)]
pub(crate) struct Answers {
    epoll: OwnedFd,
    ways: Mutex<HashMap<u64, Weak<Way>>>,
}

impl Answers {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            epoll: epoll::create(CreateFlags::CLOEXEC)?,
            ways: Mutex::default(),
        })
    }

    fn follow(&self, way: &Arc<Way>) -> io::Result<()> {
        let number = Arc::as_ptr(way) as u64;
        self.ways.lock().insert(number, Arc::downgrade(way));
        let data = EventData::new_u64(number);
        Ok(epoll::add(&self.epoll, &way.socket, data, EventFlags::IN)?)
    }

    fn wait(&self) -> io::Result<Vec<Arc<Way>>> {
        let mut events = Vec::with_capacity(MOST_ANSWERS);
        match epoll::wait(
            &self.epoll,
            rustix::buffer::spare_capacity(&mut events),
            None,
        ) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        let mut ways = self.ways.lock();
        ways.retain(|_, way| way.strong_count() > 0);
        let mut ready = Vec::new();
        for event in &events {
            let number = event.data.u64();
            let Some(way) = ways.get(&number).and_then(Weak::upgrade) else {
                continue;
            };
            let flags = event.flags;
            if flags.intersects(EventFlags::HUP | EventFlags::ERR) {
                ways.remove(&number);
                let _ = epoll::delete(&self.epoll, &way.socket);
            }
            ready.push(way);
        }
        Ok(ready)
    }
}

impl InputWay {
    pub(crate) fn new(socket: OwnedFd, answers: &Answers) -> io::Result<Self> {
        let way = Arc::new(Way {
            socket,
            waiting: Mutex::default(),
            keys: Mutex::default(),
        });
        answers.follow(&way)?;
        Ok(Self(way))
    }

    pub(crate) fn expect_answer(&self, sequence: u32, press: Press) {
        self.0.keys.lock().asked.insert(sequence, press);
    }

    pub(crate) fn give(&self, message: Vec<u8>) {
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

    fn take_answers(&self) -> Vec<(Press, bool)> {
        let mut answers = Vec::new();
        let mut answer = [0; LONGEST_ANSWER];
        while let Ok((len, _)) = recv(&self.socket, &mut answer[..], RecvFlags::DONTWAIT)
            && len > 0
        {
            let word = |at: usize| {
                let bytes = answer.get(at..at + 4)?;
                Some(u32::from_le_bytes(bytes.try_into().ok()?))
            };
            if word(0) != Some(FINISHED) {
                continue;
            }
            let press = word(4).and_then(|sequence| self.keys.lock().asked.remove(&sequence));
            answers.extend(press.map(|press| (press, answer[8] != 0)));
        }
        answers
    }

    fn catch_up(&self) {
        loop {
            if let Err(error) = self.wait() {
                tracing::warn!(%error, "app takes no input any more");
                return self.waiting.lock().clear();
            }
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

    fn wait(&self) -> io::Result<()> {
        let mut files = [PollFd::from_borrowed_fd(
            self.socket.as_fd(),
            PollFlags::OUT,
        )];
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

    fn replacement(&self, system: &System, press: &Press, was_used: bool) -> Option<Press> {
        let replaced = &mut self.keys.lock().replaced;
        let code = match press.is_pressed {
            true if was_used => return None,
            true => {
                let held = Modifiers(press.modifiers);
                let known = system
                    .keyboard
                    .lock()
                    .characters
                    .replacement(press.code, held);
                let code = known.or((press.code == ESCAPE).then_some(BACK))?;
                replaced.insert(press.code, code);
                code
            }
            false => replaced.remove(&press.code)?,
        };
        Some(press.replaced_by(code))
    }
}

impl System {
    pub(crate) fn serve_answers(self: &Arc<Self>) -> io::Result<()> {
        let (answers, system) = (Arc::clone(&self.answers), Arc::downgrade(self));
        thread::Builder::new()
            .name(ANSWERS_THREAD.to_owned())
            .spawn(move || {
                loop {
                    let ready = match answers.wait() {
                        Ok(ready) => ready,
                        Err(error) => {
                            return tracing::error!(%error, "what apps do with input is lost");
                        }
                    };
                    let Some(system) = system.upgrade() else {
                        return;
                    };
                    for way in ready {
                        for (press, was_used) in way.take_answers() {
                            if let Some(press) = way.replacement(&system, &press, was_used) {
                                InputWay(Arc::clone(&way)).give(press.message());
                            }
                        }
                    }
                }
            })
            .map(drop)
    }
}
