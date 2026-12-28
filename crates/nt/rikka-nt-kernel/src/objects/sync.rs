use std::convert::Infallible;
use std::io;

use rikka_nt_abi::NtStatus;

use super::ntsync::{self, Device, WAIT_LIMIT};
use super::signal::{Attempt, Holder, Kind, Signal, event_word, is_signaled};
use crate::shared_data::{UNIX_EPOCH_IN_TICKS, monotonic_nanoseconds};

const NANOSECONDS_PER_TICK: u64 = 100;

/// When a wait gives up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deadline {
    Never,
    Monotonic(u64),
    Realtime(u64),
}

impl Deadline {
    pub(crate) const PAST: Self = Self::Monotonic(0);

    /// A deadline `nanoseconds` from now.
    pub fn after(nanoseconds: u64) -> Self {
        Self::Monotonic(monotonic_nanoseconds().saturating_add(nanoseconds))
    }

    /// Reads a `LARGE_INTEGER` timeout: relative when negative, else a system
    /// time.
    pub fn from_ticks(ticks: i64) -> Self {
        if ticks == 0 {
            Self::PAST
        } else if ticks < 0 {
            let wait = ticks.unsigned_abs().saturating_mul(NANOSECONDS_PER_TICK);
            Self::after(wait)
        } else {
            let since_epoch = u64::try_from(ticks - UNIX_EPOCH_IN_TICKS).unwrap_or(0);
            Self::Realtime(since_epoch.saturating_mul(NANOSECONDS_PER_TICK))
        }
    }
}

pub(crate) type Waitable<'a> = &'a Signal;

#[derive(Debug)]
pub(crate) struct SyncDevice(Device);

fn take_first(objects: &[Waitable<'_>], owner: u32) -> Result<Option<NtStatus>, ()> {
    for (index, object) in objects.iter().enumerate() {
        match object.try_take(owner) {
            Attempt::Taken => return Ok(Some(NtStatus(index as u32))),
            Attempt::TakenOver => {
                return Ok(Some(NtStatus(NtStatus::ABANDONED.0 + index as u32)));
            }
            Attempt::Blocked => {}
            Attempt::Unknown => return Err(()),
        }
    }
    Ok(None)
}

fn are_all_signaled(objects: &[Waitable<'_>]) -> Option<bool> {
    let mut words = [0; WAIT_LIMIT];
    for (word, object) in words.iter_mut().zip(objects) {
        *word = object.steady_word()?;
        if !is_signaled(*word) {
            return Some(false);
        }
    }
    let mut pairs = words.iter().zip(objects);
    let is_same = pairs.all(|(word, object)| object.steady_word() == Some(*word));
    is_same.then_some(true)
}

impl SyncDevice {
    pub(crate) fn open() -> io::Result<Self> {
        Device::open().map(Self)
    }

    pub(crate) fn wait(
        &self,
        objects: &[Waitable<'_>],
        wants_all: bool,
        deadline: Deadline,
        owner: u32,
    ) -> Result<NtStatus, NtStatus> {
        match self.wait_or_alert(objects, wants_all, deadline, owner, None)? {
            Some(status) => Ok(status),
            None => Err(NtStatus::UNSUCCESSFUL),
        }
    }

    pub(crate) fn wait_or_alert(
        &self,
        objects: &[Waitable<'_>],
        wants_all: bool,
        deadline: Deadline,
        owner: u32,
        alert: Option<&Event>,
    ) -> Result<Option<NtStatus>, NtStatus> {
        if objects.is_empty() && alert.is_none() || objects.len() > WAIT_LIMIT {
            return Err(NtStatus::INVALID_PARAMETER_1);
        }
        if !wants_all || objects.len() == 1 {
            match take_first(objects, owner) {
                Ok(Some(status)) => return Ok(Some(status)),
                Ok(None) if deadline == Deadline::PAST => return Ok(Some(NtStatus::TIMEOUT)),
                _ => {}
            }
        } else {
            match are_all_signaled(objects) {
                Some(true) => return Ok(Some(NtStatus::SUCCESS)),
                Some(false) if deadline == Deadline::PAST => return Ok(Some(NtStatus::TIMEOUT)),
                _ => {}
            }
        }
        for object in objects {
            object.object(&self.0)?;
        }
        let alert = alert.map(|alert| alert.0.object(&self.0)).transpose()?;
        let objects = objects.iter().filter_map(|object| object.moved());
        self.0.wait(objects, wants_all, deadline, owner, alert)
    }
}

/// An event, reset by hand or by the wait it ends.
#[derive(Debug)]
pub struct Event(Signal);

impl Event {
    pub(crate) fn new(is_manual: bool, is_signaled: bool) -> Self {
        Self(Signal::new(Kind::Event { is_manual }, is_signaled.into()))
    }

    pub(crate) fn wakes_one(&self) -> bool {
        !matches!(self.0.kind(), Kind::Event { is_manual: true })
    }

    pub(crate) fn of_end() -> Self {
        Self(Signal::new(Kind::Event { is_manual: true }, 0).lasting())
    }

    fn change(&self, to: bool, request: std::ffi::c_ulong) -> Result<bool, NtStatus> {
        let changed = self
            .0
            .update(|word| Ok::<_, Infallible>(event_word(word, to)));
        let Ok(before) = changed;
        match before {
            Some(before) => Ok(is_signaled(before)),
            None => self.0.ask(request, [0]).map(|[before]| before != 0),
        }
    }

    /// Signals the event and says whether it was.
    pub fn set(&self) -> Result<bool, NtStatus> {
        self.change(true, ntsync::EVENT_SET)
    }

    /// Clears the event and says whether it was signaled.
    pub fn reset(&self) -> Result<bool, NtStatus> {
        self.change(false, ntsync::EVENT_RESET)
    }

    pub(crate) fn pulse(&self) -> Result<bool, NtStatus> {
        self.change(false, ntsync::EVENT_PULSE)
    }

    pub(crate) fn state(&self) -> Result<(bool, bool), NtStatus> {
        match self.0.word() {
            Some(word) => {
                let is_manual = matches!(self.0.kind(), Kind::Event { is_manual: true });
                Ok((is_manual, is_signaled(word)))
            }
            None => {
                let [is_manual, is_signaled] = self.0.ask(ntsync::EVENT_READ, [0; 2])?;
                Ok((is_manual != 0, is_signaled != 0))
            }
        }
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        &self.0
    }
}

#[derive(Debug)]
pub(crate) struct Semaphore {
    signal: Signal,
    limit: u32,
}

impl Semaphore {
    pub(crate) fn new(count: u32, limit: u32) -> Self {
        Self {
            signal: Signal::new(Kind::Semaphore { limit }, count.into()),
            limit,
        }
    }

    pub(crate) fn release(&self, count: u32) -> Result<u32, NtStatus> {
        let before = self.signal.update(|word| {
            let sum = word + u64::from(count);
            if sum > self.limit.into() {
                Err(NtStatus::SEMAPHORE_LIMIT_EXCEEDED)
            } else {
                Ok(sum)
            }
        })?;
        match before {
            Some(before) => Ok(before as u32),
            None => {
                let [before] = self.signal.ask(ntsync::SEMAPHORE_RELEASE, [count])?;
                Ok(before)
            }
        }
    }

    pub(crate) fn state(&self) -> Result<(u32, u32), NtStatus> {
        match self.signal.word() {
            Some(word) => Ok((word as u32, self.limit)),
            None => {
                let [count, limit] = self.signal.ask(ntsync::SEMAPHORE_READ, [0; 2])?;
                Ok((count, limit))
            }
        }
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        &self.signal
    }
}

#[derive(Debug)]
pub(crate) struct Mutant(Signal);

impl Mutant {
    pub(crate) fn new(owner: Option<u32>) -> Self {
        let holder = Holder {
            owner: owner.unwrap_or_default(),
            count: owner.is_some().into(),
            is_abandoned: false,
        };
        Self(Signal::new(Kind::Mutant, holder.to_word()))
    }

    pub(crate) fn release(&self, owner: u32) -> Result<u32, NtStatus> {
        let before = self.0.update(|word| {
            let holder = Holder::from_word(word);
            if holder.count == 0 || holder.owner != owner {
                return Err(NtStatus::MUTANT_NOT_OWNED);
            }
            let count = holder.count - 1;
            Ok(Holder {
                owner: if count == 0 { 0 } else { owner },
                count,
                is_abandoned: false,
            }
            .to_word())
        })?;
        match before {
            Some(before) => Ok(Holder::from_word(before).count),
            None => {
                let [_, count] = self.0.ask(ntsync::MUTEX_UNLOCK, [owner, 0])?;
                Ok(count)
            }
        }
    }

    pub(crate) fn abandon(&self, owner: u32) {
        let changed = self.0.update(|word| {
            let holder = Holder::from_word(word);
            if holder.count == 0 || holder.owner != owner {
                return Err(());
            }
            Ok(Holder {
                is_abandoned: true,
                ..Holder::default()
            }
            .to_word())
        });
        if changed == Ok(None) {
            let _ = self.0.ask(ntsync::MUTEX_KILL, [owner]);
        }
    }

    pub(crate) fn state(&self) -> Result<(u32, u32), NtStatus> {
        match self.0.word().map(Holder::from_word) {
            Some(holder) => Ok((holder.owner, holder.count)),
            None => {
                let [owner, count] = self.0.ask(ntsync::MUTEX_READ, [0; 2])?;
                Ok((owner, count))
            }
        }
    }

    pub(crate) fn waitable(&self) -> Waitable<'_> {
        &self.0
    }
}
