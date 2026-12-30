use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_abi::layout::{narrow_teb, teb};
use rikka_nt_kernel::subsystem::{
    Event, User, Width, call_user, code_page, current_thread_id, environment_of, new_event,
    process_id, thread_environment,
};
use rikka_nt_shared::Mutex;
use rustc_hash::FxHashMap;

use crate::contacts::Heard;
use crate::geometry::Point;
use crate::keyboard::KeyStates;
use crate::layout::client_info;
use crate::messages::{Incoming, Queue, milliseconds};
use crate::mouse::{Click, Tracking};
use crate::raw::Reports;
use crate::record::{Record, WORDS};
use crate::session::Session;

const CLIENT_THREAD_SETUP: u32 = 84;
const EXPECTED_VERSION: u32 = 0x0a00;

#[derive(Debug)]
pub(crate) struct ThreadState {
    pub(crate) id: u32,
    pub(crate) process: u32,
    pub(crate) queue: Queue,
    record_at: usize,
    pub(crate) keys: Mutex<KeyStates>,
    pub(crate) last_click: Mutex<Option<Click>>,
    pub(crate) tracked: Mutex<Vec<Tracking>>,
    pub(crate) last_point: Mutex<Point>,
    pub(crate) last_time: AtomicU32,
    is_menu_ended: AtomicBool,
    pub(crate) desktop: AtomicU64,
    pub(crate) current_hook: AtomicU32,
    pub(crate) reports: Mutex<Reports>,
    pub(crate) heard: Mutex<Heard>,
    pub(crate) extra: AtomicU64,
    pub(crate) incoming: Mutex<Vec<Incoming>>,
    is_idle: AtomicBool,
    pub(crate) accent: Mutex<Option<u16>>,
    pub(crate) injected: AtomicU16,
    told_of_focus: AtomicU32,
}

impl ThreadState {
    pub(crate) fn note_idle(&self, session: &Session) {
        if self.is_idle.swap(true, Ordering::Relaxed) {
            return;
        }
        let told = session
            .threads
            .idle_event(self.process)
            .and_then(|idle| idle.set());
        if let Err(status) = told {
            tracing::warn!(%status, "failed to tell of idle program");
        }
    }

    pub(crate) fn focus_moment(&self) -> u32 {
        let now = milliseconds();
        let before = self.told_of_focus.load(Ordering::Relaxed);
        let is_later = now.wrapping_sub(before).cast_signed() > 0;
        let moment = if is_later || before == 0 {
            now
        } else {
            before.wrapping_add(1)
        };
        self.told_of_focus.store(moment, Ordering::Relaxed);
        moment
    }

    pub(crate) fn is_menu_ended(&self, will_be: bool) -> bool {
        self.is_menu_ended.swap(will_be, Ordering::Relaxed)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Threads {
    by_id: Mutex<FxHashMap<u32, Arc<ThreadState>>>,
    idle: Mutex<FxHashMap<u32, Arc<Event>>>,
    pointed: AtomicU32,
}

impl Threads {
    pub(crate) fn point(&self, id: u32) -> Option<Arc<ThreadState>> {
        let left = self.pointed.swap(id, Ordering::Relaxed);
        self.get(left).filter(|_| left != id)
    }

    pub(crate) fn get(&self, id: u32) -> Option<Arc<ThreadState>> {
        self.by_id.lock().get(&id).cloned()
    }

    pub(crate) fn of_process(&self, process: u32) -> Vec<u32> {
        let threads = self.by_id.lock();
        let own = threads.values().filter(|thread| thread.process == process);
        own.map(|thread| thread.id).collect()
    }

    pub(crate) fn idle_event(&self, process: u32) -> Result<Arc<Event>, NtStatus> {
        let mut idle = self.idle.lock();
        if let Some(known) = idle.get(&process) {
            return Ok(known.clone());
        }
        let event = Arc::new(new_event(true));
        idle.insert(process, event.clone());
        Ok(event)
    }

    pub(crate) fn forget_process(&self, process: u32) -> Vec<u32> {
        self.idle.lock().remove(&process);
        let mut threads = self.by_id.lock();
        let gone = threads.values().filter(|thread| thread.process == process);
        let gone: Vec<u32> = gone.map(|thread| thread.id).collect();
        threads.retain(|id, _| !gone.contains(id));
        gone
    }

    pub(crate) fn forget(&self, id: u32) -> Option<usize> {
        let gone = self.by_id.lock().remove(&id);
        gone.map(|thread| thread.record_at)
    }
}

pub(crate) fn current(session: &Session) -> Result<Arc<ThreadState>, NtStatus> {
    session
        .threads
        .get(current_thread_id())
        .ok_or(NtStatus::INVALID_CID)
}

pub(crate) fn client_field<T>(offset: usize) -> User<T> {
    User::new(thread_environment() + (teb::WIN32_CLIENT + offset) as u64)
}

pub(crate) fn set_hooks(thread: u32, kinds: u32) -> Result<(), NtStatus> {
    let environment = environment_of(thread).ok_or(NtStatus::INVALID_CID)?;
    let at = environment + (teb::WIN32_CLIENT + client_info::HOOKS) as u64;
    User::new(at).write(u64::from(kinds))
}

pub(crate) fn attach(session: &'static Session) -> Result<(), NtStatus> {
    let id = current_thread_id();
    let at = {
        let mut windows = session.windows.lock();
        let at = windows
            .heap
            .allocate(WORDS * 4)
            .ok_or(NtStatus::NO_MEMORY)?;
        session.desktop.clear(at, WORDS * 4);
        windows
            .attentions
            .add_thread(id, Record::new(session.desktop.words(at)));
        at
    };
    let record = Record::new(session.desktop.words(at));
    let state = Arc::new(ThreadState {
        id,
        process: process_id(),
        queue: Queue::new(record)?,
        record_at: at,
        keys: Mutex::new([0; 256]),
        last_click: Mutex::default(),
        tracked: Mutex::default(),
        told_of_focus: AtomicU32::default(),
        last_point: Mutex::default(),
        last_time: AtomicU32::new(0),
        is_menu_ended: AtomicBool::new(false),
        desktop: AtomicU64::new(0),
        current_hook: AtomicU32::new(0),
        reports: Mutex::default(),
        heard: Mutex::default(),
        extra: AtomicU64::new(0),
        incoming: Mutex::default(),
        is_idle: AtomicBool::new(false),
        accent: Mutex::default(),
        injected: AtomicU16::new(0),
    });
    session.threads.by_id.lock().insert(id, state);
    client_field(client_info::DESKTOP_INFO).write(session.desktop_info())?;
    let record_address = session.desktop.address() + at as u64;
    client_field(client_info::RECORD).write(record_address)?;
    client_field(client_info::DESKTOP_DELTA).write(session.desktop.address())?;
    client_field(client_info::EXPECTED_VERSION).write(EXPECTED_VERSION)?;
    let layout = session.input.layout();
    let layout = layout.map_or(0, |layout| u64::from(layout.identifier));
    client_field(client_info::KEYBOARD_LAYOUT).write(layout)?;
    client_field(client_info::CODE_PAGE).write(code_page().number())?;
    const NO_DEVICE_CONTEXT: u64 = u64::MAX;
    const FULL: u32 = 0x4d8;
    let wide = thread_environment();
    User::new(wide + teb::BATCH_OFFSET as u64).write(FULL)?;
    User::new(wide + teb::BATCH_DEVICE_CONTEXT as u64).write(NO_DEVICE_CONTEXT)?;
    if Width::of_process() == Width::Narrow {
        let offset = User::<i32>::new(wide + teb::NARROW_OFFSET as u64).read()?;
        let narrow = wide.wrapping_add_signed(offset.into());
        User::new(narrow + narrow_teb::BATCH_OFFSET as u64).write(FULL)?;
        User::new(narrow + narrow_teb::BATCH_DEVICE_CONTEXT as u64)
            .write(NO_DEVICE_CONTEXT as u32)?;
    }
    let mark = thread_environment() + teb::WIN32_THREAD as u64;
    User::new(mark).write(u64::from(id))?;
    set_hooks(id, session.hooks.kinds_for(id))?;
    call_user(CLIENT_THREAD_SETUP, 0, |_| Vec::new()).map(drop)
}
