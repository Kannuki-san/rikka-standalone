use std::sync::Arc;

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};

use super::arguments::{DONE, Flag, Reply};
use super::fields::Fields;
use super::room;
use super::sync::{create, open};
use crate::cpu::User;
use crate::objects::{Caller, Deadline, Object, Timer};
use crate::process::Process;
use crate::shared_data::{monotonic_nanoseconds, realtime_nanoseconds};

const NOTIFICATION: u32 = 0;
const SYNCHRONIZATION: u32 = 1;
const MANUAL_RESET: u32 = 0x8000_0000;
const NANOSECONDS_PER_TICK: u64 = 100;
const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;

fn timer(handle: Handle) -> Result<Arc<Timer>, NtStatus> {
    match &*Process::current().handles.get(handle)? {
        Object::Timer(timer) => Ok(timer.clone()),
        _ => Err(NtStatus::OBJECT_TYPE_MISMATCH),
    }
}

fn due(at: User<i64>) -> Result<u64, NtStatus> {
    Ok(match Deadline::from_ticks(at.read()?) {
        Deadline::Monotonic(at) => at,
        Deadline::Realtime(at) => {
            monotonic_nanoseconds() + at.saturating_sub(realtime_nanoseconds())
        }
        Deadline::Never => return Err(NtStatus::INVALID_PARAMETER_2),
    })
}

pub(super) fn create_timer(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    kind: u32,
) -> Reply {
    if !matches!(kind, NOTIFICATION | SYNCHRONIZATION) {
        return Err(NtStatus::INVALID_PARAMETER_4);
    }
    create(handle, access, attributes, |_| {
        Ok(Object::Timer(Timer::new(kind == NOTIFICATION)))
    })
}

pub(super) fn create_high_resolution(
    handle: User<Handle>,
    _reserved: u64,
    attributes: User<ObjectAttributes>,
    kind: u32,
    access: u32,
) -> Reply {
    create(handle, access, attributes, |_| {
        Ok(Object::Timer(Timer::new(kind & MANUAL_RESET != 0)))
    })
}

pub(super) fn create_resilient(handle: User<Handle>, provider: User<u32>, access: u32) -> Reply {
    provider.read()?;
    create_high_resolution(handle, 0, User::new(0), SYNCHRONIZATION, access)
}

pub(super) fn set_resilient(handle: Handle, at: User<i64>) -> Reply {
    match at.given() {
        Some(at) => set_high_resolution(handle, at, User::new(0), 0),
        None => cancel_high_resolution(handle, 0),
    }
}

pub(super) fn open_timer(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::Timer(_))
    })
}

pub(super) fn set(
    handle: Handle,
    at: User<i64>,
    routine: u64,
    context: u64,
    _resumes: Flag,
    period: u32,
    previous: User<u8>,
) -> Reply {
    let caller = caller(routine, context)?;
    let period = u64::from(period) * NANOSECONDS_PER_MILLISECOND;
    let was_set = timer(handle)?.set(due(at)?, period, caller)?;
    if let Some(previous) = previous.given() {
        previous.write(was_set.into())?;
    }
    DONE
}

fn caller(routine: u64, context: u64) -> Result<Option<Caller>, NtStatus> {
    if routine == 0 {
        return Ok(None);
    }
    Ok(Some(Caller {
        thread: Process::current().threads.current()?,
        routine,
        context,
    }))
}

pub(super) fn set_coalescable(handle: Handle, class: u32, from: User<u64>, _len: u32) -> Reply {
    if class != 0 {
        return Err(NtStatus::INVALID_INFO_CLASS);
    }
    let word = |index: usize| from.at(index).read();
    let previous = word(5)?;
    let period = u64::from(word(4)? as u32) * NANOSECONDS_PER_MILLISECOND;
    let caller = caller(word(1)?, word(2)?)?;
    let was_set = timer(handle)?.set(due(from.cast())?, period, caller)?;
    if let Some(previous) = User::<u8>::new(previous).given() {
        previous.write(was_set.into())?;
    }
    DONE
}

pub(super) fn set_high_resolution(
    handle: Handle,
    at: User<i64>,
    period: User<i64>,
    _parameters: u64,
) -> Reply {
    let period = match period.given() {
        Some(period) => period.read()?.unsigned_abs() * NANOSECONDS_PER_TICK,
        None => 0,
    };
    timer(handle)?.set(due(at)?, period, None)?;
    DONE
}

pub(super) fn cancel(handle: Handle, previous: User<u8>) -> Reply {
    let was_set = timer(handle)?.cancel();
    if let Some(previous) = previous.given() {
        previous.write(was_set.into())?;
    }
    DONE
}

pub(super) fn cancel_high_resolution(handle: Handle, _parameters: u64) -> Reply {
    timer(handle)?.cancel();
    DONE
}

pub(super) fn query(
    handle: Handle,
    class: u32,
    to: User<u8>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    const LEN: u32 = 0x10;
    match (class, len) {
        (0, LEN) => {}
        (0, _) => return Err(NtStatus::INFO_LENGTH_MISMATCH),
        _ => return Err(NtStatus::INVALID_INFO_CLASS),
    }
    room::touch(to, len.into(), 4)?;
    room::touch_len(returned)?;
    let (left, is_signaled) = timer(handle)?.state()?;
    Fields::default()
        .word(left / NANOSECONDS_PER_TICK)
        .half(is_signaled.into())
        .half(0)
        .reply(to, len, returned)
}
