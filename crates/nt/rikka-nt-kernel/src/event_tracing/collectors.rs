use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_etl::{Buffer, BufferKind, Event};
use rikka_nt_shared::{Condvar, Mutex};

use super::file::LogFile;
use crate::counter;
use crate::services::canonical_bytes;
use crate::session::Session;
use crate::shared_data::system_time;
use crate::text::from_utf16_bytes;

const IS_READ_AS_IT_COMES: u32 = 0x100;

pub(crate) const MOST_SESSIONS: u16 = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Settings {
    buffer_kilobytes: u32,
    least_buffers: u32,
    most_buffers: u32,
    pub(super) most_megabytes: u32,
    pub(super) mode: u32,
    flush_seconds: u32,
    flags: u32,
    age_limit: u32,
}

unsafe impl Plain for Settings {}

impl Settings {
    fn of_automatic(name: &str) -> Option<(Self, [u8; 16])> {
        const SESSIONS: &str =
            "\\REGISTRY\\MACHINE\\SYSTEM\\CurrentControlSet\\Control\\WMI\\Autologger";
        let sessions = Session::current().registry.open(None, SESSIONS).ok()?;
        let session = sessions.subkey(name).ok()??;
        let number = |name| session.value(name).and_then(|value| value.number());
        let settings = (number("Start") == Some(1)).then(|| Self {
            buffer_kilobytes: number("BufferSize").unwrap_or(0),
            least_buffers: number("MinimumBuffers").unwrap_or(0),
            most_buffers: number("MaximumBuffers").unwrap_or(0),
            most_megabytes: number("MaxFileSize").unwrap_or(0),
            mode: number("LogFileMode").unwrap_or(0),
            flush_seconds: number("FlushTimer").unwrap_or(0),
            flags: number("EnableKernelFlags").unwrap_or(0),
            age_limit: 0,
        })?;
        let identifier = session.value("GUID").and_then(|value| {
            let digits = from_utf16_bytes(&value.data).ok()?;
            let digits = digits.replace(|digit: char| !digit.is_ascii_hexdigit(), "");
            u128::from_str_radix(&digits, 16).ok()
        });
        Some((settings, canonical_bytes(identifier.unwrap_or_default())))
    }

    fn completed(mut self) -> Self {
        const USUAL_KILOBYTES: u32 = 64;
        const MOST_KILOBYTES: u32 = 1024;
        const LEAST_BUFFERS: u32 = 16;
        const MOST_BUFFERS: u32 = 256;
        self.buffer_kilobytes = match self.buffer_kilobytes {
            0 => USUAL_KILOBYTES,
            kilobytes => kilobytes.min(MOST_KILOBYTES),
        };
        self.least_buffers = self.least_buffers.clamp(2, LEAST_BUFFERS);
        self.most_buffers = self.most_buffers.clamp(LEAST_BUFFERS, MOST_BUFFERS);
        self
    }

    pub(super) fn buffer_len(&self) -> usize {
        self.buffer_kilobytes as usize * 1024
    }

    fn patience(&self) -> Duration {
        Duration::from_secs(self.flush_seconds.max(1).into())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Statistics {
    buffers: u32,
    free_buffers: u32,
    events_lost: u32,
    buffers_written: u32,
    file_buffers_lost: u32,
    reader_buffers_lost: u32,
}

unsafe impl Plain for Statistics {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Clock {
    #[default]
    Counter,
    Time,
    Cycles,
}

impl Clock {
    pub(crate) fn from_number(number: u32) -> Self {
        match number {
            2 => Self::Time,
            3 => Self::Cycles,
            _ => Self::Counter,
        }
    }

    pub(crate) fn number(self) -> u32 {
        match self {
            Self::Counter => 1,
            Self::Time => 2,
            Self::Cycles => 3,
        }
    }

    pub(super) fn now(self) -> u64 {
        match self {
            Self::Counter => counter::value() as u64,
            Self::Time => system_time() as u64,
            Self::Cycles => unsafe { std::arch::x86_64::_rdtsc() },
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub(crate) name: String,
    pub(crate) settings: Settings,
    pub(crate) identifier: [u8; 16],
    pub(crate) clock: Clock,
    pub(crate) file: Option<PathBuf>,
}

type Full = Arc<Vec<u8>>;

#[derive(Debug, Default)]
struct Queue {
    full: VecDeque<Full>,
    lost: u32,
}

impl Queue {
    fn push(&mut self, full: Full, most: usize) {
        if self.full.len() == most {
            self.full.pop_front();
            self.lost += 1;
        }
        self.full.push_back(full);
    }
}

#[derive(Debug)]
struct State {
    settings: Settings,
    statistics: Statistics,
    buffer: Buffer,
    backlog: Queue,
    readers: BTreeMap<u64, Queue>,
    next_reader: u64,
    file: Option<LogFile>,
    is_stopped: bool,
}

#[derive(Debug)]
pub(super) enum Found {
    Events { full: Full, lost_before: u32 },
    Nothing,
    End,
}

#[derive(Debug)]
pub(crate) struct Collector {
    pub(crate) number: u16,
    pub(crate) name: String,
    pub(crate) identifier: [u8; 16],
    pub(crate) clock: Clock,
    pub(crate) file: Option<PathBuf>,
    state: Mutex<State>,
    changed: Condvar,
}

impl Collector {
    fn new(number: u16, mut request: Request) -> Result<Self, NtStatus> {
        request.settings = request.settings.completed();
        let settings = request.settings;
        let file = request.file.as_deref();
        let file = file.map(|path| LogFile::create(path, &request, number));
        let file = file.transpose()?;
        let state = State {
            settings,
            statistics: Statistics::default(),
            buffer: Buffer::new(BufferKind::Events, settings.buffer_len(), number),
            backlog: Queue::default(),
            readers: BTreeMap::new(),
            next_reader: 0,
            file,
            is_stopped: false,
        };
        Ok(Self {
            number,
            name: request.name,
            identifier: request.identifier,
            clock: request.clock,
            file: request.file,
            state: Mutex::new(state),
            changed: Condvar::new(),
        })
    }

    pub(crate) fn settings(&self) -> Settings {
        self.state.lock().settings
    }

    pub(crate) fn statistics(&self) -> Statistics {
        let state = self.state.lock();
        Statistics {
            buffers: state.settings.least_buffers,
            free_buffers: state.settings.least_buffers - 1,
            ..state.statistics
        }
    }

    pub(crate) fn written_len(&self) -> u64 {
        let state = self.state.lock();
        u64::from(state.statistics.buffers_written) * state.settings.buffer_len() as u64
    }

    pub(crate) fn is_read_as_it_comes(&self) -> bool {
        self.settings().mode & IS_READ_AS_IT_COMES != 0
    }

    pub(crate) fn update(&self, wanted: Settings) {
        let mut state = self.state.lock();
        let settings = &mut state.settings;
        settings.mode &= !IS_READ_AS_IT_COMES;
        settings.mode |= wanted.mode & IS_READ_AS_IT_COMES;
        settings.flags = wanted.flags;
        if wanted.flush_seconds != 0 {
            settings.flush_seconds = wanted.flush_seconds;
        }
        if wanted.most_buffers != 0 {
            settings.most_buffers = wanted.most_buffers;
        }
        *settings = settings.completed();
    }

    fn complete(&self, state: &mut State) {
        let next = Buffer::new(BufferKind::Events, state.settings.buffer_len(), self.number);
        let buffer = std::mem::replace(&mut state.buffer, next);
        let sequence = u64::from(state.statistics.buffers_written);
        let full = Arc::new(buffer.finish(sequence, self.clock.now()));
        state.statistics.buffers_written += 1;
        if let Some(file) = &mut state.file
            && !file.append(&full, state.settings.mode, state.settings.most_megabytes)
        {
            state.statistics.file_buffers_lost += 1;
        }
        if state.settings.mode & IS_READ_AS_IT_COMES == 0 {
            return;
        }
        let most = state.settings.most_buffers as usize;
        if state.readers.is_empty() {
            state.backlog.push(full, most);
            return;
        }
        for queue in state.readers.values_mut() {
            queue.push(full.clone(), most);
        }
        self.changed.notify_all();
    }

    pub(crate) fn write(&self, event: &Event) {
        let event = event.at(self.clock.now());
        let mut state = self.state.lock();
        if state.is_stopped || state.buffer.push(&event) {
            return;
        }
        if !state.buffer.is_empty() {
            self.complete(&mut state);
        }
        if !state.buffer.push(&event) {
            state.statistics.events_lost += 1;
        }
    }

    pub(crate) fn flush(&self) {
        let mut state = self.state.lock();
        if !state.buffer.is_empty() {
            self.complete(&mut state);
        }
    }

    pub(super) fn stop(&self) {
        self.flush();
        let mut state = self.state.lock();
        state.is_stopped = true;
        if let Some(file) = state.file.take() {
            file.finish();
        }
        self.changed.notify_all();
    }

    pub(super) fn add_reader(&self) -> u64 {
        let mut state = self.state.lock();
        let reader = state.next_reader;
        state.next_reader += 1;
        let backlog = std::mem::take(&mut state.backlog);
        state.readers.insert(reader, backlog);
        reader
    }

    pub(super) fn remove_reader(&self, reader: u64) {
        self.state.lock().readers.remove(&reader);
        self.changed.notify_all();
    }

    pub(super) fn take(&self, reader: u64) -> Found {
        let has_none = |state: &mut State| {
            let queue = state.readers.get(&reader);
            !state.is_stopped && queue.is_some_and(|queue| queue.full.is_empty())
        };
        let state = self.state.lock();
        let patience = state.settings.patience();
        let (mut state, _) = self.changed.wait_timeout_while(state, patience, has_none);
        let is_stopped = state.is_stopped;
        let Some(queue) = state.readers.get_mut(&reader) else {
            return Found::End;
        };
        match queue.full.pop_front() {
            Some(full) => Found::Events {
                full,
                lost_before: std::mem::take(&mut queue.lost),
            },
            None if is_stopped => Found::End,
            None => Found::Nothing,
        }
    }

    pub(super) fn put_back(&self, reader: u64, full: Full) {
        const PATIENCE: Duration = Duration::from_millis(100);
        let mut state = self.state.lock();
        state.statistics.reader_buffers_lost += 1;
        if let Some(queue) = state.readers.get_mut(&reader) {
            queue.full.push_front(full);
        }
        let is_there = |state: &mut State| state.readers.contains_key(&reader);
        drop(self.changed.wait_timeout_while(state, PATIENCE, is_there));
    }
}

#[derive(Debug, Default)]
pub(crate) struct Collectors(Mutex<BTreeMap<String, Arc<Collector>>>);

impl Collectors {
    pub(crate) fn start(&self, request: Request) -> Result<Arc<Collector>, NtStatus> {
        const FIRST: u16 = 3;
        let mut known = self.0.lock();
        let is_same = |name: &String| name.eq_ignore_ascii_case(&request.name);
        if known.keys().any(is_same) {
            return Err(NtStatus::OBJECT_NAME_COLLISION);
        }
        let number = (FIRST..MOST_SESSIONS)
            .find(|number| !known.values().any(|taken| taken.number == *number))
            .ok_or(NtStatus::INSUFFICIENT_RESOURCES)?;
        let collector = Arc::new(Collector::new(number, request)?);
        known.insert(collector.name.clone(), collector.clone());
        Ok(collector)
    }

    pub(crate) fn all(&self) -> Vec<Arc<Collector>> {
        self.0.lock().values().cloned().collect()
    }

    pub(crate) fn numbered(&self, number: u16) -> Option<Arc<Collector>> {
        let known = self.0.lock();
        let mut collectors = known.values();
        let found = collectors.find(|collector| collector.number == number);
        found.cloned()
    }

    pub(crate) fn named(&self, name: &str) -> Option<Arc<Collector>> {
        let known = self.0.lock();
        let mut sessions = known.iter();
        let found = sessions.find(|(known, _)| known.eq_ignore_ascii_case(name));
        if let Some((_, collector)) = found {
            return Some(collector.clone());
        }
        drop(known);
        let (settings, identifier) = Settings::of_automatic(name)?;
        let request = Request {
            name: name.to_owned(),
            settings,
            identifier,
            clock: Clock::default(),
            file: None,
        };
        self.start(request).ok()
    }

    pub(super) fn remove(&self, collector: &Collector) {
        self.0.lock().remove(&collector.name);
    }
}
