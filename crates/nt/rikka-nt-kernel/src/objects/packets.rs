use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Condvar, Mutex};

use super::Object;
use super::completion::{IoCompletion, Packet};
use super::sync::{Deadline, Event, SyncDevice};
use crate::session::Session;

const WATCHED_LIMIT: usize = 63;

#[derive(Debug, Default)]
enum Progress {
    #[default]
    Idle,
    Waiting(u64),
    Posted {
        port: Arc<Object>,
        ticket: u64,
    },
}

#[derive(Debug, Default)]
pub(crate) struct WaitCompletionPacket {
    progress: Mutex<Progress>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cancellation {
    Done,
    TooLate,
    NothingToCancel,
}

#[derive(Debug)]
struct Watched {
    ticket: u64,
    target: Arc<Object>,
    port: Arc<Object>,
    owner: Arc<Object>,
    packet: Packet,
}

#[derive(Debug)]
struct Group {
    changed: Event,
    watched: Mutex<Vec<Arc<Watched>>>,
    is_retired: AtomicBool,
    thread: Arc<Departure>,
}

#[derive(Debug, Default)]
struct Departure {
    has_left: Mutex<bool>,
    left: Condvar,
}

#[derive(Debug, Default)]
struct Groups {
    next_ticket: u64,
    is_retired: bool,
    groups: Vec<Arc<Group>>,
}

#[derive(Debug, Default)]
pub(crate) struct Watchers {
    groups: Mutex<Groups>,
}

fn packet_of(object: &Arc<Object>) -> Result<&WaitCompletionPacket, NtStatus> {
    object.expect()
}

impl Watched {
    fn fire(&self) {
        let Ok(owner) = packet_of(&self.owner) else {
            return;
        };
        let mut progress = owner.progress.lock();
        if !matches!(*progress, Progress::Waiting(ticket) if ticket == self.ticket) {
            return;
        }
        let posted = self
            .port
            .expect::<IoCompletion>()
            .and_then(|port| port.post_for_wait(self.packet, self.ticket));
        *progress = Progress::Posted {
            port: self.port.clone(),
            ticket: self.ticket,
        };
        drop(progress);
        if let Err(status) = posted {
            tracing::warn!(%status, "failed to post completed wait");
        }
    }
}

impl Group {
    fn start() -> Result<Arc<Self>, NtStatus> {
        let group = Arc::new(Self {
            changed: Event::new(false, false),
            watched: Mutex::default(),
            is_retired: AtomicBool::new(false),
            thread: Arc::default(),
        });
        let watching = group.clone();
        rikka_nt_shared::spawn(
            std::thread::Builder::new().name("rikka-nt-waits".into()),
            move || {
                watching.run();
                let thread = watching.thread.clone();
                drop(watching);
                *thread.has_left.lock() = true;
                thread.left.notify_all();
            },
        )
        .map_err(|_| NtStatus::INSUFFICIENT_RESOURCES)?;
        Ok(group)
    }

    fn run(&self) {
        let device = &Session::current().sync;
        let owner = unsafe { libc::gettid() } as u32;
        while !self.is_retired.load(Ordering::Acquire) {
            let watched = self.watched.lock().clone();
            let mut waitables = vec![self.changed.waitable()];
            waitables.extend(
                watched
                    .iter()
                    .filter_map(|entry| entry.target.waitable().ok()),
            );
            let status = match device.wait(&waitables, false, Deadline::Never, owner) {
                Ok(status) => status,
                Err(status) => {
                    if self.sort_out(device, &watched, owner) {
                        continue;
                    }
                    tracing::error!(%status, "failed to wait for completion packets");
                    return;
                }
            };
            let index = (status.0 % NtStatus::ABANDONED.0) as usize;
            if let Some(entry) = index.checked_sub(1).and_then(|index| watched.get(index)) {
                self.complete(entry);
            }
        }
    }

    fn complete(&self, entry: &Watched) {
        self.forget(entry.ticket);
        if let Err(status) = entry.target.restore_after_wait() {
            tracing::error!(%status, "failed to restore what a wait took");
        }
        entry.fire();
    }

    fn sort_out(&self, device: &SyncDevice, watched: &[Arc<Watched>], owner: u32) -> bool {
        let mut has_changed = false;
        for entry in watched {
            let state = entry
                .target
                .waitable()
                .and_then(|target| device.wait(&[target], false, Deadline::after(0), owner));
            match state {
                Ok(NtStatus::TIMEOUT) => continue,
                Ok(_) => self.complete(entry),
                Err(status) => {
                    tracing::warn!(%status, "gave up on an object that was waited for");
                    self.forget(entry.ticket);
                }
            }
            has_changed = true;
        }
        has_changed
    }

    fn retire(&self) {
        const LIMIT: Duration = Duration::from_secs(1);
        self.is_retired.store(true, Ordering::Release);
        if let Err(status) = self.changed.set() {
            tracing::warn!(%status, "failed to end the waits of a process");
            return;
        }
        drop(
            self.thread
                .left
                .wait_timeout_while(self.thread.has_left.lock(), LIMIT, |has_left| !*has_left),
        );
        let watched = std::mem::take(&mut *self.watched.lock());
        drop(watched);
    }

    fn forget(&self, ticket: u64) -> bool {
        let mut watched = self.watched.lock();
        let before = watched.len();
        watched.retain(|entry| entry.ticket != ticket);
        watched.len() < before
    }
}

impl Watchers {
    pub(crate) fn watch(
        &self,
        owner: Arc<Object>,
        target: Arc<Object>,
        port: Arc<Object>,
        packet: Packet,
    ) -> Result<(), NtStatus> {
        target.waitable()?;
        port.expect::<IoCompletion>()?;
        let mut groups = self.groups.lock();
        if groups.is_retired {
            return Err(NtStatus::PROCESS_IS_TERMINATING);
        }
        groups.next_ticket += 1;
        let ticket = groups.next_ticket;
        let mut progress = packet_of(&owner)?.progress.lock();
        let is_busy = match &*progress {
            Progress::Idle => false,
            Progress::Waiting(_) => true,
            Progress::Posted { port, ticket } => port.expect::<IoCompletion>()?.has_ticket(*ticket),
        };
        if is_busy {
            return Err(NtStatus::INVALID_PARAMETER_1);
        }
        let free = groups
            .groups
            .iter()
            .find(|group| group.watched.lock().len() < WATCHED_LIMIT)
            .cloned();
        let group = match free {
            Some(group) => group,
            None => {
                let group = Group::start()?;
                groups.groups.push(group.clone());
                group
            }
        };
        *progress = Progress::Waiting(ticket);
        drop(progress);
        group.watched.lock().push(Arc::new(Watched {
            ticket,
            target,
            port,
            owner,
            packet,
        }));
        group.changed.set()?;
        Ok(())
    }

    pub(crate) fn retire(&self) {
        let mut groups = self.groups.lock();
        groups.is_retired = true;
        let retired = std::mem::take(&mut groups.groups);
        drop(groups);
        for group in retired {
            group.retire();
        }
    }

    pub(crate) fn cancel(
        &self,
        device: &SyncDevice,
        owner: &Arc<Object>,
        takes_back: bool,
    ) -> Result<Cancellation, NtStatus> {
        let mut progress = packet_of(owner)?.progress.lock();
        let ticket = match &*progress {
            Progress::Idle => return Ok(Cancellation::NothingToCancel),
            Progress::Waiting(ticket) => *ticket,
            Progress::Posted { port, ticket } => {
                let port = port.expect::<IoCompletion>()?;
                let cancellation = if takes_back && port.take_back(device, *ticket) {
                    Cancellation::Done
                } else if port.has_ticket(*ticket) {
                    return Ok(Cancellation::TooLate);
                } else {
                    Cancellation::NothingToCancel
                };
                *progress = Progress::Idle;
                return Ok(cancellation);
            }
        };
        *progress = Progress::Idle;
        drop(progress);
        let groups = self.groups.lock().groups.clone();
        for group in groups {
            if group.forget(ticket) {
                group.changed.set()?;
                break;
            }
        }
        Ok(Cancellation::Done)
    }
}
