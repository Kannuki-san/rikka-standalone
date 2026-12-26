use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::Duration;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Condvar, Mutex};

use super::{Device, Opening};
use crate::cpu::User;
use crate::io::{Progress, Request};
use crate::services::Fields;
use crate::session::Session;

const FILE_DEVICE_MAILSLOT: u32 = 0x0c;
const NO_MESSAGE: u32 = u32::MAX;

mod class {
    pub(super) const NAME: u32 = 9;
    pub(super) const QUERY: u32 = 26;
    pub(super) const SET: u32 = 27;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Patience {
    Forever,
    For(Duration),
}

impl Patience {
    const NANOSECONDS_PER_TICK: u64 = 100;

    fn from_ticks(ticks: i64) -> Self {
        match ticks {
            -1 | i64::MIN => Self::Forever,
            ticks => Self::For(Duration::from_nanos(
                ticks
                    .unsigned_abs()
                    .saturating_mul(Self::NANOSECONDS_PER_TICK),
            )),
        }
    }

    fn ticks(self) -> i64 {
        match self {
            Self::Forever => -1,
            Self::For(time) => -((time.as_nanos() / u128::from(Self::NANOSECONDS_PER_TICK)) as i64),
        }
    }
}

#[derive(Debug)]
struct State {
    messages: VecDeque<Vec<u8>>,
    readers: VecDeque<Arc<Request>>,
    patience: Patience,
    is_open: bool,
}

#[derive(Debug)]
struct Slot {
    name: String,
    longest: usize,
    quota: u32,
    state: Mutex<State>,
    answered: Condvar,
}

#[derive(Debug, Default)]
pub(crate) struct Mailslots(Mutex<BTreeMap<String, Weak<Slot>>>);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) quota: u32,
    pub(crate) longest: u32,
    pub(crate) patience: Option<i64>,
}

#[derive(Debug)]
struct Reader(Arc<Slot>);

#[derive(Debug)]
struct Writer(Arc<Slot>);

fn take(messages: &mut VecDeque<Vec<u8>>, capacity: usize) -> Option<Result<Vec<u8>, NtStatus>> {
    match messages.front()? {
        first if first.len() > capacity => Some(Err(NtStatus::BUFFER_TOO_SMALL)),
        _ => messages.pop_front().map(Ok),
    }
}

impl Slot {
    fn expire(&self, request: &Arc<Request>, after: Duration) {
        let is_waiting = |state: &mut State| {
            state
                .readers
                .iter()
                .any(|reader| Arc::ptr_eq(reader, request) && reader.is_pending())
        };
        let (mut state, _) = self
            .answered
            .wait_timeout_while(self.state.lock(), after, is_waiting);
        state.readers.retain(|reader| !Arc::ptr_eq(reader, request));
        drop(state);
        if request.claim() {
            request.complete(NtStatus::IO_TIMEOUT, &[]);
        }
    }

    fn receive(self: &Arc<Self>, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let mut state = self.state.lock();
        if let Some(message) = take(&mut state.messages, request.capacity()) {
            return message.map(Progress::done);
        }
        let patience = state.patience;
        if patience == Patience::For(Duration::ZERO) {
            return Err(NtStatus::IO_TIMEOUT);
        }
        request.defer();
        state.readers.push_back(request.clone());
        drop(state);
        if let Patience::For(time) = patience {
            let (slot, request) = (self.clone(), request.clone());
            let clock = std::thread::Builder::new().name("rikka-nt-mailslot".into());
            rikka_nt_shared::spawn(clock, move || slot.expire(&request, time))
                .map_err(|_| NtStatus::INSUFFICIENT_RESOURCES)?;
        }
        Ok(Progress::Pending)
    }

    fn send(&self, bytes: Vec<u8>) -> Result<Progress, NtStatus> {
        let len = bytes.len();
        if self.longest != 0 && len > self.longest {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let mut state = self.state.lock();
        if !state.is_open {
            return Err(NtStatus::OBJECT_NAME_NOT_FOUND);
        }
        state.messages.push_back(bytes);
        while !state.messages.is_empty()
            && let Some(reader) = state.readers.pop_front()
        {
            if !reader.claim() {
                continue;
            }
            match take(&mut state.messages, reader.capacity()) {
                Some(Ok(message)) => reader.complete(NtStatus::SUCCESS, &message),
                Some(Err(status)) => reader.complete(status, &[]),
                None => {}
            }
        }
        drop(state);
        self.answered.notify_all();
        Ok(Progress::Moved(len))
    }

    fn query(&self, class: u32) -> Option<Fields> {
        match class {
            class::NAME => {
                let name = crate::text::to_utf16_bytes(&format!("\\{}", self.name));
                Some(Fields::default().half(name.len() as u32).bytes(&name))
            }
            class::QUERY => {
                let state = self.state.lock();
                let next = state.messages.front();
                let fields = Fields::default()
                    .half(self.longest as u32)
                    .half(self.quota)
                    .half(next.map_or(NO_MESSAGE, |message| message.len() as u32))
                    .half(state.messages.len() as u32)
                    .word(state.patience.ticks() as u64);
                Some(fields)
            }
            _ => None,
        }
    }
}

pub(crate) fn create(name: &str, limits: Limits) -> Result<Arc<dyn Device>, NtStatus> {
    if name.is_empty() {
        return Err(NtStatus::OBJECT_NAME_INVALID);
    }
    let mut slots = Session::current().mailslots.0.lock();
    slots.retain(|_, slot| slot.strong_count() > 0);
    let folded = name.to_lowercase();
    if slots.contains_key(&folded) {
        return Err(NtStatus::OBJECT_NAME_COLLISION);
    }
    let slot = Arc::new(Slot {
        name: name.to_owned(),
        longest: limits.longest as usize,
        quota: limits.quota,
        state: Mutex::new(State {
            messages: VecDeque::new(),
            readers: VecDeque::new(),
            patience: limits
                .patience
                .map_or(Patience::Forever, Patience::from_ticks),
            is_open: true,
        }),
        answered: Condvar::new(),
    });
    slots.insert(folded, Arc::downgrade(&slot));
    Ok(Arc::new(Reader(slot)))
}

pub(super) fn open(name: &str, _opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
    let slots = Session::current().mailslots.0.lock();
    let slot = slots.get(&name.to_lowercase()).and_then(Weak::upgrade);
    slot.filter(|slot| slot.state.lock().is_open)
        .map(|slot| Arc::new(Writer(slot)) as Arc<dyn Device>)
        .ok_or(NtStatus::OBJECT_NAME_NOT_FOUND)
}

impl Device for Reader {
    fn kind(&self) -> u32 {
        FILE_DEVICE_MAILSLOT
    }

    fn read(&self, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        self.0.receive(request)
    }

    fn query(&self, class: u32) -> Option<Fields> {
        self.0.query(class)
    }

    fn set(&self, class: u32, bytes: &[u8]) -> Result<(), NtStatus> {
        if class != class::SET {
            return Err(NtStatus::INVALID_INFO_CLASS);
        }
        let at = bytes.first_chunk().ok_or(NtStatus::INFO_LENGTH_MISMATCH)?;
        let ticks = User::new(u64::from_le_bytes(*at)).read()?;
        self.0.state.lock().patience = Patience::from_ticks(ticks);
        Ok(())
    }

    fn close(&self) {
        let mut state = self.0.state.lock();
        state.is_open = false;
        state.messages.clear();
        let readers = std::mem::take(&mut state.readers);
        drop(state);
        self.0.answered.notify_all();
        for reader in readers {
            if reader.claim() {
                reader.complete(NtStatus::CANCELLED, &[]);
            }
        }
        let folded = self.0.name.to_lowercase();
        Session::current().mailslots.0.lock().remove(&folded);
    }
}

impl Device for Writer {
    fn kind(&self) -> u32 {
        FILE_DEVICE_MAILSLOT
    }

    fn write(&self, bytes: Vec<u8>, _request: &Arc<Request>) -> Result<Progress, NtStatus> {
        self.0.send(bytes)
    }

    fn query(&self, class: u32) -> Option<Fields> {
        self.0.query(class)
    }
}
