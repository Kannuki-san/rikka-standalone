use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rikka_nt_abi::layout::peb;
use rikka_nt_abi::{ClientId, NtStatus};
use rikka_nt_shared::Mutex;

use super::news::{News, Report};
use super::{Debugger, telling};
use crate::process::Process;
use crate::thread::STILL_ACTIVE;

#[derive(Debug)]
pub(crate) struct Debugged {
    debugger: Mutex<Option<Arc<Debugger>>>,
    is_inherited: AtomicBool,
    has_told_start: AtomicBool,
    has_told_end: AtomicBool,
}

impl Default for Debugged {
    fn default() -> Self {
        Self::by(None)
    }
}

impl Debugged {
    pub(crate) fn by(debugger: Option<Arc<Debugger>>) -> Self {
        Self {
            debugger: Mutex::new(debugger),
            is_inherited: AtomicBool::new(true),
            has_told_start: AtomicBool::new(false),
            has_told_end: AtomicBool::new(false),
        }
    }

    pub(crate) fn debugger(&self) -> Option<Arc<Debugger>> {
        self.debugger.lock().clone()
    }

    pub(crate) fn inherited(&self) -> Option<Arc<Debugger>> {
        self.is_inherited().then(|| self.debugger()).flatten()
    }

    pub(crate) fn is_inherited(&self) -> bool {
        self.is_inherited.load(Ordering::Acquire)
    }

    pub(crate) fn set_inherited(&self, is_inherited: bool) {
        self.is_inherited.store(is_inherited, Ordering::Release);
    }

    pub(super) fn leave(&self, debugger: &Arc<Debugger>) -> bool {
        let is_known = |known: &mut Arc<Debugger>| Arc::ptr_eq(known, debugger);
        self.debugger.lock().take_if(is_known).is_some()
    }

    pub(super) fn tells_start(&self) -> bool {
        !self.has_told_start.swap(true, Ordering::AcqRel)
    }

    pub(super) fn tells_end(&self) -> bool {
        !self.has_told_end.swap(true, Ordering::AcqRel)
    }
}

fn mark(process: &Process, is_debugged: bool) {
    let blocks = [Some(process.peb), process.narrow.map(|narrow| narrow.peb)];
    for block in blocks.into_iter().flatten() {
        let at = block + peb::BEING_DEBUGGED as u64;
        if let Err(status) = process.write_memory(at, &[is_debugged.into()]) {
            tracing::warn!(%status, "failed to mark process as debugged");
        }
    }
}

pub(crate) fn release(process: &Process) {
    mark(process, false);
}

pub(crate) fn attach(process: &Arc<Process>, debugger: &Arc<Debugger>) -> Result<(), NtStatus> {
    if process.is_current() {
        return Err(NtStatus::ACCESS_DENIED);
    }
    if process.exit_status() != STILL_ACTIVE {
        return Err(NtStatus::PROCESS_IS_TERMINATING);
    }
    let (program, modules) = process.within(|process| {
        let program = telling::program_of(process);
        let others = telling::modules_of(process);
        Ok((program, others))
    })?;
    let mut known = process.debugged.debugger.lock();
    if known.is_some() {
        return Err(NtStatus::PORT_ALREADY_SET);
    }
    process.debugged.tells_start();
    let mut threads = process.threads.all();
    threads.sort_by_key(|thread| (thread.created, thread.id()));
    let mut reports = Vec::with_capacity(threads.len() + modules.len());
    let first = threads.first().ok_or(NtStatus::UNSUCCESSFUL)?.client;
    let mut program = Some(program);
    for thread in threads {
        if thread.announce() {
            continue;
        }
        thread.suspend();
        let news = match program.take() {
            Some(program) => News::ProcessStarted {
                process: process.clone(),
                thread: thread.clone(),
                program,
            },
            None => News::ThreadStarted(thread.clone()),
        };
        reports.push(Report::new(thread.client, news, Some(thread)));
    }
    let loaded = modules.into_iter().map(News::Loaded);
    reports.extend(loaded.map(|news| Report::new(first, news, None)));
    *known = Some(debugger.clone());
    debugger.post(reports.into_iter().map(Arc::new));
    drop(known);
    mark(process, true);
    Ok(())
}

pub(crate) fn end(process: &Process, status: NtStatus) {
    let Some(debugger) = process.debugged.debugger.lock().take() else {
        return;
    };
    if !process.debugged.tells_end() {
        debugger.forget(process.id());
        return;
    }
    let client = ClientId {
        process: process.id().into(),
        thread: 0,
    };
    let news = News::ProcessEnded(status.0);
    debugger.post([Arc::new(Report::new(client, news, None))]);
}

pub(crate) fn detach(process: &Arc<Process>, debugger: &Arc<Debugger>) -> Result<(), NtStatus> {
    if !process.debugged.leave(debugger) {
        return Err(NtStatus::PORT_NOT_SET);
    }
    for thread in process.threads.all() {
        thread.forget_announcement();
    }
    mark(process, false);
    debugger.forget(process.id());
    Ok(())
}
