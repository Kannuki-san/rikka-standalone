use std::convert::Infallible;
use std::fs::File;
use std::io::{self, Seek, SeekFrom};

use rikka_worker::{EventFd, EventNotifier, Stop, Worker};
use rustix::event::{PollFd, PollFlags, poll};

use crate::table::MOUNTINFO;

const THREAD: &str = "rikka-mounts";

struct Ending(EventNotifier);

impl Stop for Ending {
    fn stop(&self) {
        if let Err(error) = self.0.notify() {
            tracing::warn!("failed to stop mount watcher: {error}");
        }
    }
}

/// Calls back, on a thread of its own, whenever something was mounted or unmounted.
#[derive(Debug)]
pub struct MountWatcher {
    _worker: Worker<Ending>,
}

impl MountWatcher {
    pub fn start(changed: impl Fn() + Send + 'static) -> io::Result<MountWatcher> {
        let table = File::open(MOUNTINFO)?;
        let (notifier, wake_fd) = rikka_worker::event_fd()?;
        let worker = Worker::spawn(THREAD, Ending(notifier), move || {
            Ok::<_, Infallible>(move || follow(table, &wake_fd, &changed))
        })
        .map_err(io::Error::other)?;
        Ok(MountWatcher { _worker: worker })
    }
}

fn follow(mut table: File, wake_fd: &EventFd, changed: &impl Fn()) {
    if let Err(error) = reread(&mut table) {
        tracing::warn!(%error, "failed to read {MOUNTINFO}, no longer watching mounts");
        return;
    }
    loop {
        let mut ready = [
            PollFd::new(&table, PollFlags::PRI | PollFlags::ERR),
            PollFd::new(wake_fd, PollFlags::IN),
        ];
        match poll(&mut ready, None) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => {
                tracing::warn!(%error, "failed to poll {MOUNTINFO}, no longer watching mounts");
                return;
            }
        }
        if !ready[1].revents().is_empty() {
            return;
        }
        if ready[0].revents().is_empty() {
            continue;
        }
        if let Err(error) = reread(&mut table) {
            tracing::warn!(%error, "failed to read {MOUNTINFO}, no longer watching mounts");
            return;
        }
        changed();
    }
}

fn reread(table: &mut File) -> io::Result<()> {
    table.seek(SeekFrom::Start(0))?;
    io::copy(table, &mut io::sink())?;
    Ok(())
}
