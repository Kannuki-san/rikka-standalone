use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rikka_nt_abi::{ClientId, NtStatus};
use rikka_nt_shared::Mutex;

use super::news::Report;
use crate::objects::{Event, Waitable};
use crate::process::Process;
use crate::session::Session;

#[derive(Debug)]
struct Queued {
    report: Arc<Report>,
    is_read: bool,
}

#[derive(Debug, Default)]
struct Queue {
    reports: Vec<Queued>,
    is_closed: bool,
}

impl Queue {
    fn next(&self) -> Option<usize> {
        self.reports.iter().position(|queued| {
            let is_answered = |other: &Queued| {
                !other.is_read || other.report.client.process != queued.report.client.process
            };
            !queued.is_read && self.reports.iter().all(is_answered)
        })
    }
}

#[derive(Debug)]
pub(crate) struct Debugger {
    queue: Mutex<Queue>,
    arrived: Event,
    kills_on_close: AtomicBool,
    handles: AtomicU32,
}

impl Debugger {
    pub(crate) fn new(kills_on_close: bool) -> Self {
        Self {
            queue: Mutex::default(),
            arrived: Event::new(true, false),
            kills_on_close: kills_on_close.into(),
            handles: AtomicU32::new(0),
        }
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        self.arrived.waitable()
    }

    pub(crate) fn set_kills_on_close(&self, kills: bool) {
        self.kills_on_close.store(kills, Ordering::Release);
    }

    fn announce(&self) {
        if let Err(status) = self.arrived.set() {
            tracing::error!(%status, "failed to wake debugger");
        }
    }

    pub(super) fn post(&self, reports: impl IntoIterator<Item = Arc<Report>>) {
        let reports = reports.into_iter().map(|report| Queued {
            report,
            is_read: false,
        });
        let mut queue = self.queue.lock();
        if queue.is_closed {
            drop(queue);
            for queued in reports {
                queued.report.answer(NtStatus::DEBUGGER_INACTIVE);
            }
            return;
        }
        queue.reports.extend(reports);
        self.announce();
    }

    pub(crate) fn read(&self) -> Result<Option<Arc<Report>>, NtStatus> {
        let mut queue = self.queue.lock();
        if queue.is_closed {
            return Err(NtStatus::DEBUGGER_INACTIVE);
        }
        let Some(index) = queue.next() else {
            self.arrived.reset()?;
            return Ok(None);
        };
        let queued = &mut queue.reports[index];
        queued.is_read = true;
        Ok(Some(queued.report.clone()))
    }

    pub(crate) fn answer(&self, client: ClientId, status: NtStatus) -> Result<(), NtStatus> {
        let mut queue = self.queue.lock();
        let index = queue
            .reports
            .iter()
            .position(|queued| {
                let known = queued.report.client;
                queued.is_read && (known.process, known.thread) == (client.process, client.thread)
            })
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        let answered = queue.reports.remove(index);
        if queue.next().is_some() {
            self.announce();
        }
        drop(queue);
        answered.report.answer(status);
        Ok(())
    }

    pub(super) fn forget(&self, process: u32) {
        let mut queue = self.queue.lock();
        let (of_process, others) = std::mem::take(&mut queue.reports)
            .into_iter()
            .partition::<Vec<_>, _>(|queued| queued.report.client.process == u64::from(process));
        queue.reports = others;
        drop(queue);
        for queued in of_process {
            queued.report.answer(NtStatus::DEBUGGER_INACTIVE);
        }
    }

    pub(crate) fn add_handle(&self) {
        self.handles.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn remove_handle(self: &Arc<Self>) {
        if self.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.close();
        }
    }

    fn close(self: &Arc<Self>) {
        let watched: Vec<Arc<Process>> = Session::current()
            .processes()
            .into_iter()
            .filter(|process| process.debugged.leave(self))
            .collect();
        for process in &watched {
            super::release(process);
            if self.kills_on_close.load(Ordering::Acquire) {
                process.terminate(NtStatus::DEBUGGER_INACTIVE);
            }
        }
        let mut queue = self.queue.lock();
        queue.is_closed = true;
        let reports = std::mem::take(&mut queue.reports);
        self.announce();
        drop(queue);
        for queued in reports {
            queued.report.answer(NtStatus::DEBUGGER_INACTIVE);
        }
    }
}
