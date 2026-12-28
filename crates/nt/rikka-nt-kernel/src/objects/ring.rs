use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};

use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_shared::{Mutex, RwLock};

use super::{Event, Object, Section};
use crate::memory::{Placement, Protect};
use crate::process::Process;

const SUBMISSION_LEN: u64 = 64;
const SUBMISSIONS_AT: u64 = 0x10;
const SUBMISSION_ROOM: u64 = 0x50;
const COMPLETION_LEN: u64 = 24;
const COMPLETIONS_AT: u64 = 8;
const COMPLETION_ROOM: u64 = 32;
const HEAD_AT: u64 = 0;
const TAIL_AT: u64 = 4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct RingShape {
    pub(crate) version: u32,
    pub(crate) submissions: u32,
    pub(crate) completions: u32,
}

impl RingShape {
    fn completions_from(self) -> u64 {
        u64::from(self.submissions) * SUBMISSION_LEN + SUBMISSION_ROOM
    }

    fn len(self) -> u64 {
        self.completions_from() + u64::from(self.completions) * COMPLETION_LEN + COMPLETION_ROOM
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RingBuffer {
    pub(crate) address: u64,
    pub(crate) len: u32,
}

#[derive(Debug)]
struct Progress {
    submitted: u64,
    completed: u64,
    awaited: Option<u64>,
    event: Option<Arc<Object>>,
    is_mapped: bool,
}

#[derive(Debug)]
pub(crate) struct IoRing {
    process: Arc<Process>,
    shape: RingShape,
    submission_queue: u64,
    completion_queue: u64,
    progress: Mutex<Progress>,
    is_reached: Event,
    is_submitting: AtomicBool,
    handle_count: AtomicU32,
    pub(crate) files: RwLock<Vec<Handle>>,
    pub(crate) buffers: RwLock<Vec<Option<RingBuffer>>>,
}

pub(crate) struct Submitting<'a>(&'a AtomicBool);

impl Drop for Submitting<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl IoRing {
    pub(crate) fn new(shape: RingShape) -> Result<Self, NtStatus> {
        let process = Process::current_shared();
        let len = shape.len();
        let queues = Section::anonymous(len)?.map(
            &process.memory,
            Placement::ANYWHERE,
            0,
            len as usize,
            Protect::READ_WRITE,
        )?;
        let submission_queue = queues.start as u64;
        Ok(Self {
            process,
            shape,
            submission_queue,
            completion_queue: submission_queue + shape.completions_from(),
            progress: Mutex::new(Progress {
                submitted: 0,
                completed: 0,
                awaited: None,
                event: None,
                is_mapped: true,
            }),
            is_reached: Event::new(false, false),
            is_submitting: AtomicBool::new(false),
            handle_count: AtomicU32::new(0),
            files: RwLock::default(),
            buffers: RwLock::default(),
        })
    }

    pub(crate) fn queues(&self) -> [u64; 2] {
        [self.submission_queue, self.completion_queue]
    }

    pub(crate) fn is_of_current_process(&self) -> bool {
        self.process.is_current()
    }

    pub(crate) fn is_reached(&self) -> &Event {
        &self.is_reached
    }

    fn number(&self, at: u64) -> Result<u32, NtStatus> {
        let mut number = [0; 4];
        self.process.read_memory(at, &mut number)?;
        Ok(u32::from_le_bytes(number))
    }

    fn set_number(&self, at: u64, number: u32) -> Result<(), NtStatus> {
        self.process.write_memory(at, &number.to_le_bytes())
    }

    pub(crate) fn begin_submitting(&self) -> Result<Submitting<'_>, NtStatus> {
        if self.is_submitting.swap(true, Ordering::Acquire) {
            return Err(NtStatus::IORING_SUBMIT_IN_PROGRESS);
        }
        Ok(Submitting(&self.is_submitting))
    }

    pub(crate) fn waiting_submissions(&self) -> Result<(u32, u32), NtStatus> {
        let tail = self.number(self.submission_queue + TAIL_AT)?;
        let head = self.number(self.submission_queue + HEAD_AT)?;
        let count = tail.wrapping_sub(head);
        if count > self.shape.submissions {
            return Err(NtStatus::IORING_CORRUPT);
        }
        Ok((head, count))
    }

    pub(crate) fn take_submission(&self, head: u32) -> Result<[u8; 64], NtStatus> {
        let index = u64::from(head & (self.shape.submissions - 1));
        let at = self.submission_queue + SUBMISSIONS_AT + index * SUBMISSION_LEN;
        let mut submission = [0; SUBMISSION_LEN as usize];
        self.process.read_memory(at, &mut submission)?;
        self.set_number(self.submission_queue + HEAD_AT, head.wrapping_add(1))?;
        Ok(submission)
    }

    pub(crate) fn note_submitted(&self) {
        self.progress.lock().submitted += 1;
    }

    fn unread(&self) -> Result<u64, NtStatus> {
        let tail = self.number(self.completion_queue + TAIL_AT)?;
        let head = self.number(self.completion_queue + HEAD_AT)?;
        Ok(tail.wrapping_sub(head).into())
    }

    pub(crate) fn check_room_for(&self, count: u32) -> Result<(), NtStatus> {
        let progress = self.progress.lock();
        let expected = self.unread()? + progress.submitted - progress.completed;
        if expected + u64::from(count) > self.shape.completions.into() {
            return Err(NtStatus::IORING_COMPLETION_QUEUE_TOO_FULL);
        }
        Ok(())
    }

    /// Plans to wait until `wanted` completions are unread, or all there will
    /// be, and says whether some of them are still to come.
    pub(crate) fn plan_wait(
        &self,
        coming: u32,
        wanted: Option<u32>,
        takes_fewer: bool,
    ) -> Result<bool, NtStatus> {
        if wanted.is_some_and(|wanted| wanted > self.shape.completions) {
            return Err(NtStatus::INVALID_PARAMETER_3);
        }
        let mut progress = self.progress.lock();
        let unread = self.unread()?;
        let most = unread + progress.submitted - progress.completed + u64::from(coming);
        if most > self.shape.completions.into() {
            return Err(NtStatus::IORING_COMPLETION_QUEUE_TOO_FULL);
        }
        let wanted = match wanted.map(u64::from) {
            Some(wanted) if wanted <= most => wanted,
            Some(_) if !takes_fewer => return Err(NtStatus::INVALID_PARAMETER_3),
            _ => most,
        };
        if wanted <= unread {
            return Ok(false);
        }
        self.is_reached.reset()?;
        progress.awaited = Some(progress.completed + wanted - unread);
        Ok(true)
    }

    /// Ends a planned wait, unless what it waits for has just come.
    pub(crate) fn abandon_wait(&self) -> bool {
        self.progress.lock().awaited.take().is_some()
    }

    pub(crate) fn tell_through(&self, event: Option<Arc<Object>>) {
        let before = std::mem::replace(&mut self.progress.lock().event, event);
        drop(before);
    }

    pub(crate) fn complete(self: &Arc<Self>, id: u64, status: NtStatus, information: u64) {
        if self.process.is_current() {
            return self.note_completion(id, status, information);
        }
        let ring = self.clone();
        self.process
            .post(move |_| ring.note_completion(id, status, information));
    }

    fn note_completion(&self, id: u64, status: NtStatus, information: u64) {
        let mut progress = self.progress.lock();
        let is_first = progress.is_mapped
            && self
                .publish(id, status, information)
                .unwrap_or_else(|error| {
                    tracing::debug!(%error, "completion queue is gone");
                    false
                });
        progress.completed += 1;
        let is_reached = progress.awaited == Some(progress.completed);
        if is_reached {
            progress.awaited = None;
        }
        let event = progress.event.clone().filter(|_| is_first);
        drop(progress);
        let told = [
            is_reached.then_some(&self.is_reached),
            event.as_ref().and_then(|event| event.expect().ok()),
        ];
        for event in told.into_iter().flatten() {
            if let Err(status) = event.set() {
                tracing::error!(%status, "failed to tell of completion");
            }
        }
    }

    fn publish(&self, id: u64, status: NtStatus, information: u64) -> Result<bool, NtStatus> {
        let queue = self.completion_queue;
        let tail = self.number(queue + TAIL_AT)?;
        let next = tail.wrapping_add(1);
        if next.wrapping_sub(self.number(queue + HEAD_AT)?) > self.shape.completions {
            return Ok(false);
        }
        let mut entry = [0; COMPLETION_LEN as usize];
        entry[..8].copy_from_slice(&id.to_le_bytes());
        entry[8..12].copy_from_slice(&status.0.to_le_bytes());
        entry[16..].copy_from_slice(&information.to_le_bytes());
        let index = u64::from(tail & (self.shape.completions - 1));
        let at = queue + COMPLETIONS_AT + index * COMPLETION_LEN;
        self.process.write_memory(at, &entry)?;
        self.set_number(queue + TAIL_AT, next)?;
        fence(Ordering::SeqCst);
        Ok(next.wrapping_sub(self.number(queue + HEAD_AT)?) == 1)
    }

    pub(super) fn add_handle(&self) {
        self.handle_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn remove_handle(&self) {
        if self.handle_count.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }
        self.progress.lock().is_mapped = false;
        if !self.process.is_current() {
            return;
        }
        let queues = self.submission_queue as usize;
        if let Err(status) = self.process.memory.unmap(queues, false) {
            tracing::debug!(%status, "queues of ring were gone");
        }
    }
}
