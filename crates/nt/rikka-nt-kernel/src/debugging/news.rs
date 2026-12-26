use std::path::PathBuf;
use std::sync::Arc;

use rikka_nt_abi::{ClientId, ExceptionRecord, NtStatus};
use rikka_nt_shared::{Condvar, Mutex};

use crate::cpu::User;
use crate::process::Process;
use crate::thread::Thread;

#[derive(Clone, Debug)]
pub(crate) struct Module {
    pub(crate) base: u64,
    pub(crate) path: PathBuf,
    pub(crate) symbols: [u32; 2],
    pub(crate) name: u64,
}

impl Module {
    pub(crate) fn mapped(base: u64, path: PathBuf, name: u64) -> Self {
        const HEADERS_AT: u64 = 0x3c;
        const SYMBOLS_AT: u64 = 0xc;
        let symbols = User::<u32>::new(base + HEADERS_AT)
            .read()
            .and_then(|headers| User::new(base + u64::from(headers) + SYMBOLS_AT).read());
        Self {
            base,
            path,
            symbols: symbols.unwrap_or_default(),
            name,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum News {
    Exception {
        record: ExceptionRecord,
        is_first_chance: bool,
    },
    ThreadStarted(Arc<Thread>),
    ProcessStarted {
        process: Arc<Process>,
        thread: Arc<Thread>,
        program: Module,
    },
    ThreadEnded(u32),
    ProcessEnded(u32),
    Loaded(Module),
    Unloaded(u64),
}

#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) client: ClientId,
    pub(crate) news: News,
    held: Option<Arc<Thread>>,
    answer: Mutex<Option<NtStatus>>,
    answered: Condvar,
}

impl Report {
    pub(super) fn new(client: ClientId, news: News, held: Option<Arc<Thread>>) -> Self {
        Self {
            client,
            news,
            held,
            answer: Mutex::new(None),
            answered: Condvar::new(),
        }
    }

    pub(super) fn answer(&self, status: NtStatus) {
        *self.answer.lock() = Some(status);
        self.answered.notify_all();
        if let Some(thread) = &self.held {
            thread.resume();
        }
    }

    pub(super) fn wait(&self) -> NtStatus {
        let is_missing = |answer: &mut Option<NtStatus>| answer.is_none();
        let answer = self.answered.wait_while(self.answer.lock(), is_missing);
        answer.unwrap_or(NtStatus::DEBUGGER_INACTIVE)
    }
}
