use rikka_nt_abi::{Handle, NtStatus};

use super::arguments::{DONE, Reply};
use super::fields::Fields;
use super::object::process_of;
use crate::cpu::User;
use crate::objects::Event;
use crate::process::Process;
use crate::security::{Sid, Token};
use crate::session::Session;
use crate::states::{Instance, Scope, StateKey, StateName, States};

const LARGEST: u32 = 0x1000;

fn states() -> &'static States {
    &Session::current().states
}

fn key_of(name: User<u64>, scope: u64) -> Result<StateKey, NtStatus> {
    let name = StateName(name.read()?);
    let process = Process::current();
    let instance = match (name.scope(), scope) {
        (Scope::Everyone, _) => Instance::Everyone,
        (Scope::Session, 0) => Instance::Session(process.session()),
        (Scope::Session, session) => Instance::Session(User::new(session).read()?),
        (Scope::User, 0) => {
            let token = process.token();
            Instance::User(token.expect::<Token>()?.user().to_bytes())
        }
        (Scope::User, user) => {
            let user = User::<u8>::new(user);
            let len = Sid::len_of(user.cast().read()?);
            Instance::User(user.read_all(len)?)
        }
        (Scope::Process, 0) => Instance::Process(process.id()),
        (Scope::Process, handle) => Instance::Process(process_of(Handle(handle))?.id()),
    };
    Ok((name, instance))
}

pub(super) fn create_name(
    name: User<u64>,
    lifetime: u32,
    scope: u32,
    is_persistent: u32,
    _kind: u64,
    largest: u32,
    _descriptor: u64,
) -> Reply {
    const WELL_KNOWN: u32 = 0;
    if lifetime == WELL_KNOWN || largest > LARGEST {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    name.write(StateName::new(lifetime, scope, is_persistent as u8 != 0).0)?;
    DONE
}

pub(super) fn delete_name(name: User<u64>) -> Reply {
    states().delete(&key_of(name, 0)?);
    DONE
}

pub(super) fn delete_state(name: User<u64>, scope: u64) -> Reply {
    states().delete(&key_of(name, scope)?);
    DONE
}

pub(super) fn query_state(
    name: User<u64>,
    _kind: u64,
    scope: u64,
    stamp: User<u32>,
    to: User<u8>,
    len: User<u32>,
) -> Reply {
    let state = states().published(&key_of(name, scope)?);
    let room = len.read()?;
    stamp.write(state.stamp)?;
    len.write(state.data.len() as u32)?;
    if (room as usize) < state.data.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    to.write_all(&state.data)?;
    DONE
}

pub(super) fn update_state(
    name: User<u64>,
    from: User<u8>,
    len: u32,
    _kind: u64,
    scope: u64,
    stamp: u32,
    checks_stamp: u32,
) -> Reply {
    if len > LARGEST {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let data = from.read_all(len as usize)?;
    let expected = (checks_stamp != 0).then_some(stamp);
    let key = key_of(name, scope)?;
    let name = key.0;
    states().publish(key, data, expected)?;
    Session::current().demands.note_change(name);
    DONE
}

pub(super) fn query_name(
    name: User<u64>,
    class: u32,
    scope: u64,
    to: User<u32>,
    _len: u32,
) -> Reply {
    const EXISTS: u32 = 0;
    const HAS_SUBSCRIBERS: u32 = 1;
    const IS_QUIET: u32 = 2;
    let key = key_of(name, scope)?;
    let answer = match class {
        EXISTS => states().is_published(&key),
        HAS_SUBSCRIBERS => states().has_subscribers(&key),
        IS_QUIET => true,
        _ => return Err(NtStatus::INVALID_INFO_CLASS),
    };
    to.write(answer.into())?;
    DONE
}

pub(super) fn subscribe(
    name: User<u64>,
    stamp: u32,
    _events: u32,
    subscription: User<u64>,
) -> Reply {
    let process = Process::current().id();
    let id = states().subscribe(process, key_of(name, 0)?, stamp);
    if let Some(subscription) = subscription.given() {
        subscription.write(id)?;
    }
    DONE
}

pub(super) fn unsubscribe(name: User<u64>) -> Reply {
    let process = Process::current().id();
    states().unsubscribe(process, &key_of(name, 0)?);
    DONE
}

pub(super) fn set_event(event: Handle) -> Reply {
    let process = Process::current();
    let event = process.handles.get(event)?;
    event.expect::<Event>()?;
    states().tell_through(process.id(), event);
    DONE
}

pub(super) fn next_delivery(
    _name: User<u64>,
    subscription: User<u64>,
    _events: u32,
    status: u32,
    to: User<u8>,
    len: u32,
) -> Reply {
    const RETRY: u32 = 0xc000_022d;
    const HAS_DATA: u32 = 1;
    const TYPE_LEN: usize = 16;
    const HEADER_LEN: u32 = 48;
    let process = Process::current().id();
    if let Some(subscription) = subscription.given()
        && status == RETRY
    {
        states().redeliver(process, subscription.read()?);
    }
    if len == 0 {
        return DONE;
    }
    if len < HEADER_LEN + LARGEST {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    let Some(notice) = states().next(process) else {
        return Err(NtStatus::NO_MORE_ENTRIES);
    };
    let bytes = Fields::default()
        .word(notice.subscription)
        .word(notice.name.0)
        .half(notice.state.stamp)
        .half(notice.state.data.len() as u32)
        .half(HAS_DATA)
        .bytes(&[0; TYPE_LEN])
        .half(HEADER_LEN)
        .bytes(&notice.state.data)
        .into_bytes();
    to.write_all(&bytes)?;
    DONE
}
