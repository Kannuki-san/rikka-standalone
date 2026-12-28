use std::io;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use rikka_android_binder::{Binder, Caller, Reader, Result, Writer};
use rikka_android_interfaces::android::gui::{
    IDisplayEventConnection, IDisplayEventConnectionServer, SchedulingPolicy,
};
use rikka_sync::{Condvar, Mutex};
use rustix::net::{AddressFamily, SendFlags, SocketFlags, SocketType};
use rustix::time::{ClockId, clock_gettime};

const THREAD: &str = "rikka-android-vsync";
const NANOSECONDS: i64 = 1_000_000_000;
const EVENT_LEN: usize = 224;
const VSYNC_EVENT: u32 = u32::from_be_bytes(*b"vsyn");
const TIMELINES: usize = 7;

pub(crate) fn now() -> i64 {
    let time = clock_gettime(ClockId::Monotonic);
    time.tv_sec * NANOSECONDS + time.tv_nsec
}

/// Tells apps when to draw their next frame.
#[derive(Debug)]
pub(crate) struct Vsync {
    /// How long a frame takes, in nanoseconds.
    interval: i64,
    waiting: Mutex<Vec<Weak<Channel>>>,
    wished: Condvar,
}

#[derive(Debug)]
struct Channel {
    socket: OwnedFd,
}

impl Vsync {
    pub(crate) fn start(refresh_rate: f32) -> io::Result<Arc<Self>> {
        let vsync = Arc::new(Self {
            interval: (NANOSECONDS as f64 / f64::from(refresh_rate.max(1.0))) as i64,
            waiting: Mutex::default(),
            wished: Condvar::new(),
        });
        let served = Arc::clone(&vsync);
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || served.run())?;
        Ok(vsync)
    }

    fn run(&self) {
        let mut count = 0;
        loop {
            let mut waiting = self.waiting.lock();
            while waiting.is_empty() {
                waiting = self.wished.wait(waiting);
            }
            drop(waiting);
            let time = now();
            let next = (time / self.interval + 1) * self.interval;
            thread::sleep(Duration::from_nanos((next - time) as u64));
            count += 1;
            let event = self.event(next, count);
            let waiting = std::mem::take(&mut *self.waiting.lock());
            for channel in waiting.iter().filter_map(Weak::upgrade) {
                let flags = SendFlags::DONTWAIT | SendFlags::NOSIGNAL;
                if let Err(error) = rustix::net::send(&channel.socket, &event, flags) {
                    tracing::debug!(%error, "app misses a frame");
                }
            }
        }
    }

    /// When the last frame showed, and how long each takes.
    pub(crate) fn latest(&self) -> (i64, i64) {
        (now() / self.interval * self.interval, self.interval)
    }

    fn timelines(&self, time: i64) -> impl Iterator<Item = [i64; 3]> {
        let interval = self.interval;
        (1..=TIMELINES as i64).map(move |ahead| {
            let shown = time + ahead * interval;
            [shown / interval, shown - interval / 4, shown]
        })
    }

    fn event(&self, time: i64, count: u32) -> [u8; EVENT_LEN] {
        let mut event = [0; EVENT_LEN];
        let mut write = |at: usize, bytes: &[u8]| {
            event[at..at + bytes.len()].copy_from_slice(bytes);
        };
        write(0, &VSYNC_EVENT.to_le_bytes());
        write(16, &time.to_le_bytes());
        write(24, &count.to_le_bytes());
        write(32, &self.interval.to_le_bytes());
        write(40, &0_u32.to_le_bytes());
        write(44, &(TIMELINES as u32).to_le_bytes());
        for (index, timeline) in self.timelines(time).enumerate() {
            for (part, value) in timeline.iter().enumerate() {
                write(56 + index * 24 + part * 8, &value.to_le_bytes());
            }
        }
        event
    }

    /// A way for an app to hear of frames.
    pub(crate) fn connect(self: &Arc<Self>) -> Result<Binder> {
        let (theirs, own) = rustix::net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )
        .map_err(io::Error::from)?;
        Ok(Binder::new(IDisplayEventConnectionServer(Connection {
            vsync: Arc::clone(self),
            channel: Arc::new(Channel { socket: own }),
            theirs: Mutex::new(Some(theirs)),
        })))
    }
}

struct Connection {
    vsync: Arc<Vsync>,
    channel: Arc<Channel>,
    /// The end the app takes with it.
    theirs: Mutex<Option<OwnedFd>>,
}

impl IDisplayEventConnection for Connection {
    fn steal_receive_channel(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        let theirs = self.theirs.lock().take();
        let theirs = theirs.ok_or(rikka_android_binder::Error::Dead)?;
        answer.i32(1);
        answer.file(theirs);
        answer.file(self.channel.socket.as_fd());
        Ok(())
    }

    fn set_vsync_rate(&self, _: Caller, _: i32) -> Result<()> {
        Ok(())
    }

    fn request_next_vsync(&self, _: Caller) -> Result<()> {
        let mut waiting = self.vsync.waiting.lock();
        let channel = Arc::downgrade(&self.channel);
        if !waiting.iter().any(|known| known.ptr_eq(&channel)) {
            waiting.push(channel);
        }
        self.vsync.wished.notify_one();
        Ok(())
    }

    fn get_latest_vsync_event_data(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        let interval = self.vsync.interval;
        let last = now() / interval * interval;
        answer.i32(1);
        answer.i64(interval);
        answer.u32(0);
        answer.u32(TIMELINES as u32);
        self.vsync
            .timelines(last)
            .flatten()
            .for_each(|value| answer.i64(value));
        Ok(())
    }

    fn get_scheduling_policy(&self, _: Caller) -> Result<Option<SchedulingPolicy>> {
        Ok(Some(SchedulingPolicy::default()))
    }
}
