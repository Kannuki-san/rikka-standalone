use rikka_nt_abi::{Handle, ObjectAttributes};

use super::arguments::{DONE, Reply};
use super::sync::open;
use crate::cpu::User;
use crate::objects::{Object, SESSION};
use crate::process::Process;

fn is_session(object: &Object) -> bool {
    object.kind_name() == SESSION
}

pub(super) fn open_session(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, is_session)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tell_change(
    session: Handle,
    _number: u32,
    _time: User<i64>,
    event: u32,
    state: u32,
    previous: u32,
    _payload: User<u8>,
    _payload_len: u32,
) -> Reply {
    Process::current().handles.get(session)?;
    tracing::debug!(event, state, previous, "session changed");
    DONE
}
