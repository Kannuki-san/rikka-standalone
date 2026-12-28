use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Mutex, is_leaving};

use super::Object;
use super::completion::{IoCompletion, Packet};
use super::sync::{Deadline, SyncDevice};
use crate::process::Process;
use crate::session::Session;
use crate::thread::{NewThread, Start};

const NANOSECONDS_PER_TICK: u64 = 100;

#[derive(Debug)]
struct Staff {
    workers: u32,
    starting: u32,
    idle: u32,
    minimum: u32,
    maximum: u32,
    idle_timeout: Option<u64>,
    is_shut_down: bool,
}

#[derive(Debug)]
pub(crate) struct WorkerFactory {
    port: Arc<Object>,
    process: u32,
    thread: NewThread,
    staff: Mutex<Staff>,
}

#[derive(Debug)]
pub(crate) enum Assignment {
    Packets(Vec<Packet>),
    Leave,
}

impl WorkerFactory {
    pub(crate) fn new(
        port: Arc<Object>,
        start: Start,
        maximum: u32,
        stack_reserve: usize,
        stack_commit: usize,
    ) -> Result<Arc<Self>, NtStatus> {
        port.expect::<IoCompletion>()?;
        let factory = Arc::new(Self {
            port: port.clone(),
            process: Process::current().id(),
            thread: NewThread {
                start,
                stack_reserve,
                stack_commit,
                is_suspended: false,
            },
            staff: Mutex::new(Staff {
                workers: 0,
                starting: 0,
                idle: 0,
                minimum: 0,
                maximum: if maximum == 0 { u32::MAX } else { maximum },
                idle_timeout: None,
                is_shut_down: false,
            }),
        });
        port.expect::<IoCompletion>()?.serve(&factory);
        Ok(factory)
    }

    fn port(&self) -> Result<&IoCompletion, NtStatus> {
        self.port.expect()
    }

    pub(crate) fn staff(self: &Arc<Self>) -> Result<(), NtStatus> {
        let waiting = self.port()?.len() as u32;
        let mut staff = self.staff.lock();
        let is_needed = waiting > staff.idle || staff.workers < staff.minimum;
        if staff.is_shut_down || !is_needed || staff.workers >= staff.maximum {
            return Ok(());
        }
        staff.workers += 1;
        staff.starting += 1;
        drop(staff);
        let factory = self.clone();
        let hire = move |process: &'static Process| {
            if is_leaving() {
                return;
            }
            let hired = process.threads.spawn(factory.thread);
            if let Err(status) = hired {
                tracing::error!(%status, "failed to start worker");
                let mut staff = factory.staff.lock();
                staff.workers -= 1;
                staff.starting = staff.starting.saturating_sub(1);
            }
        };
        let own = Process::known().filter(|process| process.id() == self.process);
        if let Some(own) = own {
            hire(own);
        } else if let Some(owner) = Session::current().process(self.process) {
            owner.post(hire);
        }
        Ok(())
    }

    pub(crate) fn limit(
        self: &Arc<Self>,
        minimum: Option<u32>,
        maximum: Option<u32>,
    ) -> Result<(), NtStatus> {
        let mut staff = self.staff.lock();
        staff.minimum = minimum.unwrap_or(staff.minimum);
        staff.maximum = maximum.unwrap_or(staff.maximum);
        drop(staff);
        self.staff()
    }

    pub(crate) fn set_idle_timeout(&self, ticks: i64) {
        let timeout = ticks.unsigned_abs().saturating_mul(NANOSECONDS_PER_TICK);
        self.staff.lock().idle_timeout = (ticks != 0 && ticks != i64::MIN).then_some(timeout);
    }

    pub(crate) fn wait(&self, device: &SyncDevice, limit: usize) -> Result<Assignment, NtStatus> {
        let mut staff = self.staff.lock();
        if staff.is_shut_down {
            return Ok(Assignment::Leave);
        }
        staff.idle += 1;
        let deadline = staff.idle_timeout.map_or(Deadline::Never, Deadline::after);
        drop(staff);
        let taken = self.port()?.take(device, limit.max(1), deadline);
        let mut staff = self.staff.lock();
        staff.idle -= 1;
        if staff.is_shut_down {
            return Ok(Assignment::Leave);
        }
        let taken = taken?;
        if taken.is_empty() {
            staff.workers = staff.workers.saturating_sub(1);
            return Ok(Assignment::Leave);
        }
        Ok(Assignment::Packets(taken))
    }

    pub(crate) fn release(&self) -> Result<(), NtStatus> {
        self.port()?.post(Packet::default())
    }

    pub(crate) fn note_ready(&self) -> Result<(), NtStatus> {
        const PROCESS_IS_TERMINATING: NtStatus = NtStatus(0xc000_010a);
        let mut staff = self.staff.lock();
        if staff.is_shut_down {
            return Err(PROCESS_IS_TERMINATING);
        }
        staff.starting = staff.starting.saturating_sub(1);
        Ok(())
    }

    pub(crate) fn shut_down(&self) -> Result<u32, NtStatus> {
        let mut staff = self.staff.lock();
        staff.is_shut_down = true;
        let idle = staff.idle;
        let starting = std::mem::take(&mut staff.starting);
        drop(staff);
        for _ in 0..idle {
            self.port()?.post(Packet::default())?;
        }
        Ok(starting)
    }
}
