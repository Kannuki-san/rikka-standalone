use std::ffi::c_ulong;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Descriptor, Mutex, OnceLock};

use super::ntsync::{self, Device, call, refused};

const IS_MOVED: u64 = 1 << 63;
const IS_MOVING: u64 = 1 << 61;

const IS_SIGNALED: u64 = 1;
const RESET: u64 = 2;

pub(super) fn event_word(word: u64, is_signaled: bool) -> u64 {
    if is_signaled {
        word | IS_SIGNALED
    } else {
        ((word & !IS_SIGNALED) + RESET) & !(IS_MOVED | IS_MOVING)
    }
}

pub(super) fn is_signaled(word: u64) -> bool {
    word & IS_SIGNALED != 0
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    Event { is_manual: bool },
    Semaphore { limit: u32 },
    Mutant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Holder {
    pub(super) owner: u32,
    pub(super) count: u32,
    pub(super) is_abandoned: bool,
}

impl Holder {
    const ABANDONED: u64 = 1 << 62;
    const COUNT_AT: u32 = 32;

    pub(super) fn from_word(word: u64) -> Self {
        Self {
            owner: word as u32,
            count: ((word & !Self::ABANDONED) >> Self::COUNT_AT) as u32,
            is_abandoned: word & Self::ABANDONED != 0,
        }
    }

    pub(super) fn to_word(self) -> u64 {
        let abandoned = if self.is_abandoned {
            Self::ABANDONED
        } else {
            0
        };
        abandoned | u64::from(self.count) << Self::COUNT_AT | u64::from(self.owner)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Attempt {
    Taken,
    TakenOver,
    Blocked,
    Unknown,
}

#[derive(Debug)]
pub(crate) struct Signal {
    kind: Kind,
    word: AtomicU64,
    moving: Mutex<()>,
    object: OnceLock<Descriptor>,
    is_lasting: bool,
}

impl Signal {
    pub(super) fn new(kind: Kind, word: u64) -> Self {
        Self {
            kind,
            word: AtomicU64::new(word),
            moving: Mutex::new(()),
            object: OnceLock::new(),
            is_lasting: false,
        }
    }

    pub(super) fn lasting(self) -> Self {
        Self {
            is_lasting: true,
            ..self
        }
    }

    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    pub(super) fn moved(&self) -> Option<&Descriptor> {
        (self.word.load(Ordering::Acquire) == IS_MOVED)
            .then(|| self.object.get())
            .flatten()
    }

    pub(super) fn update<E>(
        &self,
        change: impl Fn(u64) -> Result<u64, E>,
    ) -> Result<Option<u64>, E> {
        while let Some(word) = self.word() {
            let new = change(word)?;
            let changed =
                self.word
                    .compare_exchange_weak(word, new, Ordering::AcqRel, Ordering::Acquire);
            if changed.is_ok() {
                return Ok(Some(word));
            }
        }
        Ok(None)
    }

    pub(super) fn word(&self) -> Option<u64> {
        let word = self.word.load(Ordering::Acquire);
        if word & IS_MOVING != 0 {
            return self.word_after_move();
        }
        (word != IS_MOVED).then_some(word)
    }

    #[cold]
    fn word_after_move(&self) -> Option<u64> {
        let _alone = self.moving.lock();
        let word = self.word.fetch_and(!IS_MOVING, Ordering::AcqRel) & !IS_MOVING;
        (word != IS_MOVED).then_some(word)
    }

    pub(super) fn ask<const N: usize>(
        &self,
        request: c_ulong,
        mut arguments: [u32; N],
    ) -> Result<[u32; N], NtStatus> {
        let object = self.object.get().ok_or(NtStatus::UNSUCCESSFUL)?;
        call(object, request, &mut arguments).map_err(refused)?;
        Ok(arguments)
    }

    pub(super) fn try_take(&self, owner: u32) -> Attempt {
        let taken = self.update(|word| match self.kind {
            Kind::Event { .. } if !is_signaled(word) => Err(Attempt::Blocked),
            Kind::Event { is_manual: true } => Err(Attempt::Taken),
            Kind::Event { is_manual: false } => Ok(event_word(word, false)),
            Kind::Semaphore { .. } if word == 0 => Err(Attempt::Blocked),
            Kind::Semaphore { .. } => Ok(word - 1),
            Kind::Mutant => {
                let holder = Holder::from_word(word);
                if holder.count != 0 && holder.owner != owner {
                    return Err(Attempt::Blocked);
                }
                Ok(Holder {
                    owner,
                    count: holder.count + 1,
                    is_abandoned: false,
                }
                .to_word())
            }
        });
        match taken {
            Err(attempt) => attempt,
            Ok(None) => Attempt::Unknown,
            Ok(Some(before)) => {
                let is_mutant = matches!(self.kind, Kind::Mutant);
                if is_mutant && Holder::from_word(before).is_abandoned {
                    Attempt::TakenOver
                } else {
                    Attempt::Taken
                }
            }
        }
    }

    pub(super) fn steady_word(&self) -> Option<u64> {
        match self.kind {
            Kind::Event { is_manual: true } => self.word(),
            _ => None,
        }
    }

    pub(super) fn object(&self, device: &Device) -> Result<&Descriptor, NtStatus> {
        if let Some(object) = self.moved() {
            return Ok(object);
        }
        let _alone = self.moving.lock();
        if self.moved().is_none() {
            let word = self.word.fetch_or(IS_MOVING, Ordering::AcqRel) & !IS_MOVING;
            match self.create(device, word) {
                Ok(object) => {
                    let object = Descriptor::from(object);
                    if self.is_lasting
                        && let Err(error) = object.leave_copy()
                    {
                        tracing::warn!("failed to leave a file behind: {error}");
                    }
                    let _ = self.object.set(object);
                    self.word.store(IS_MOVED, Ordering::Release);
                }
                Err(status) => {
                    self.word.store(word, Ordering::Release);
                    return Err(status);
                }
            }
        }
        self.object.get().ok_or(NtStatus::UNSUCCESSFUL)
    }

    fn create(&self, device: &Device, word: u64) -> Result<OwnedFd, NtStatus> {
        match self.kind {
            Kind::Event { is_manual } => device.create(
                ntsync::CREATE_EVENT,
                [is_manual.into(), is_signaled(word).into()],
            ),
            Kind::Semaphore { limit } => {
                device.create(ntsync::CREATE_SEMAPHORE, [word as u32, limit])
            }
            Kind::Mutant => {
                let holder = Holder::from_word(word);
                if !holder.is_abandoned {
                    return device.create(ntsync::CREATE_MUTEX, [holder.owner, holder.count]);
                }
                const NOBODY: u32 = u32::MAX;
                let made = device.create(ntsync::CREATE_MUTEX, [NOBODY, 1])?;
                call(&made, ntsync::MUTEX_KILL, &mut { NOBODY }).map_err(refused)?;
                Ok(made)
            }
        }
    }
}
