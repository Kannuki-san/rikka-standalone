use std::sync::Arc;
use std::time::Duration;

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};

use super::arguments::{DONE, Flag, Reply};
use super::object::resolve;
use crate::cpu::User;
use crate::objects::{
    Deadline, Event, KeyedEvent, Mutant, Name, Object, Semaphore, Side, Waitable,
};
use crate::process::Process;
use crate::session::Session;
use crate::thread::current_thread_id;

const NOTIFICATION_EVENT: u32 = 0;
const SYNCHRONIZATION_EVENT: u32 = 1;
const WAIT_ALL: u32 = 0;
const WAIT_ANY: u32 = 1;
const WAIT_LIMIT: usize = 64;

pub(super) fn create(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    object: impl FnOnce(String) -> Result<Object, NtStatus>,
) -> Reply {
    let process = Process::current();
    let name = Name::read(attributes)?;
    let (object, is_new) = Session::current().namespace.create(&name, object)?;
    handle.write(process.handles.insert(object, access, name.is_inherited()))?;
    Ok(if is_new {
        NtStatus::SUCCESS
    } else {
        NtStatus::OBJECT_NAME_EXISTS
    })
}

pub(super) fn open(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    is_wanted: impl Fn(&Object) -> bool,
) -> Reply {
    let process = Process::current();
    let name = Name::read(attributes)?;
    let namespace = &Session::current().namespace;
    let mut object = namespace.open(&name)?;
    while !is_wanted(&object)
        && let Some(target) = object.link_target()
    {
        object = namespace.open(&Name::absolute(target))?;
    }
    if !is_wanted(&object) {
        return Err(NtStatus::OBJECT_TYPE_MISMATCH);
    }
    handle.write(process.handles.insert(object, access, name.is_inherited()))?;
    DONE
}

pub(super) fn close(handle: Handle) -> Reply {
    let process = Process::current();
    let closed = process.handles.close(handle);
    if closed == Err(NtStatus::INVALID_HANDLE) && process.debugged.debugger().is_some() {
        let dispatcher = Session::current().dispatchers.raise;
        crate::cpu::raise_to_user(NtStatus::INVALID_HANDLE, dispatcher)?;
    }
    closed?;
    DONE
}

pub(super) fn create_event(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    kind: u32,
    Flag(is_signaled): Flag,
) -> Reply {
    let is_manual = match kind {
        NOTIFICATION_EVENT => true,
        SYNCHRONIZATION_EVENT => false,
        _ => return Err(NtStatus::INVALID_PARAMETER_4),
    };
    create(handle, access, attributes, |_| {
        Ok(Object::Event(Event::new(is_manual, is_signaled)))
    })
}

pub(super) fn open_event(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::Event(_))
    })
}

fn change_event(
    handle: Handle,
    previous: User<u32>,
    change: impl FnOnce(&Event) -> Result<bool, NtStatus>,
) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let was_signaled = change(object.expect::<Event>()?)?;
    if let Some(previous) = previous.given() {
        previous.write(was_signaled.into())?;
    }
    DONE
}

pub(super) fn set_event(handle: Handle, previous: User<u32>) -> Reply {
    change_event(handle, previous, Event::set)
}

pub(super) fn reset_event(handle: Handle, previous: User<u32>) -> Reply {
    change_event(handle, previous, Event::reset)
}

pub(super) fn clear_event(handle: Handle) -> Reply {
    change_event(handle, User::new(0), Event::reset)
}

pub(super) fn pulse_event(handle: Handle, previous: User<u32>) -> Reply {
    change_event(handle, previous, Event::pulse)
}

pub(super) fn query_event(
    handle: Handle,
    _class: u32,
    to: User<[u32; 2]>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let (is_manual, is_signaled) = object.expect::<Event>()?.state()?;
    if len != 8 {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let kind = if is_manual {
        NOTIFICATION_EVENT
    } else {
        SYNCHRONIZATION_EVENT
    };
    to.write([kind, is_signaled.into()])?;
    if let Some(returned) = returned.given() {
        returned.write(len)?;
    }
    DONE
}

pub(super) fn create_semaphore(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    count: i32,
    limit: i32,
) -> Reply {
    if limit <= 0 || !(0..=limit).contains(&count) {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    create(handle, access, attributes, |_| {
        let semaphore = Semaphore::new(count as u32, limit as u32);
        Ok(Object::Semaphore(semaphore))
    })
}

pub(super) fn open_semaphore(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::Semaphore(_))
    })
}

pub(super) fn open_mutant(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::Mutant(_))
    })
}

pub(super) fn release_semaphore(handle: Handle, count: u32, previous: User<u32>) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let before = object.expect::<Semaphore>()?.release(count)?;
    if let Some(previous) = previous.given() {
        previous.write(before)?;
    }
    DONE
}

pub(super) fn query_semaphore(
    handle: Handle,
    _class: u32,
    to: User<[u32; 2]>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let (count, limit) = object.expect::<Semaphore>()?.state()?;
    if len != 8 {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    to.write([count, limit])?;
    if let Some(returned) = returned.given() {
        returned.write(len)?;
    }
    DONE
}

pub(super) fn create_mutant(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    Flag(is_owned): Flag,
) -> Reply {
    create(handle, access, attributes, |_| {
        let mutant = Mutant::new(is_owned.then(current_thread_id));
        Ok(Object::Mutant(mutant))
    })
}

pub(super) fn release_mutant(handle: Handle, previous: User<i32>) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let held = object.expect::<Mutant>()?.release(current_thread_id())?;
    if let Some(previous) = previous.given() {
        previous.write(1 - held as i32)?;
    }
    DONE
}

pub(super) fn query_mutant(
    handle: Handle,
    _class: u32,
    to: User<[u32; 2]>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    let object = Process::current().handles.get(handle)?;
    let (owner, held) = object.expect::<Mutant>()?.state()?;
    if len != 8 {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let is_owned_here = held > 0 && owner == current_thread_id();
    to.write([(1 - held as i32) as u32, is_owned_here.into()])?;
    if let Some(returned) = returned.given() {
        returned.write(len)?;
    }
    DONE
}

pub(super) fn deadline(timeout: User<i64>) -> Result<Deadline, NtStatus> {
    timeout.given().map_or(Ok(Deadline::Never), |timeout| {
        timeout.read().map(Deadline::from_ticks)
    })
}

fn wait(objects: &[Arc<Object>], wants_all: bool, deadline: Deadline, is_alertable: bool) -> Reply {
    let waitables = objects
        .iter()
        .map(|object| object.waitable())
        .collect::<Result<Vec<_>, _>>()?;
    let status = wait_for(&waitables, wants_all, deadline, is_alertable)?;
    let is_satisfied = |index: usize| {
        let index = index as u32;
        status.0 == index || status.0 == NtStatus::ABANDONED.0 + index || wants_all
    };
    if status.0 < NtStatus::ABANDONED.0 + objects.len() as u32 {
        for (index, object) in objects.iter().enumerate() {
            if is_satisfied(index) {
                object.restore_after_wait()?;
            }
        }
    }
    Ok(status)
}

pub(crate) fn wait_for_end(object: &Object, limit: Duration) -> Reply {
    let deadline = Deadline::after(limit.as_nanos() as u64);
    wait_for(&[object.waitable()?], false, deadline, false)
}

pub(crate) fn wait_for(
    waitables: &[Waitable<'_>],
    wants_all: bool,
    deadline: Deadline,
    is_alertable: bool,
) -> Reply {
    let sync = &Session::current().sync;
    if !is_alertable {
        return sync.wait(waitables, wants_all, deadline, current_thread_id());
    }
    let thread = Process::current().threads.current()?;
    let alert = thread.alert_event();
    loop {
        if thread.has_apcs() {
            crate::cpu::deliver_apcs();
            return Ok(NtStatus::USER_APC);
        }
        let owner = current_thread_id();
        if thread.take_alert() {
            return Ok(NtStatus::ALERTED);
        }
        if let Some(status) =
            sync.wait_or_alert(waitables, wants_all, deadline, owner, Some(alert))?
        {
            return Ok(status);
        }
    }
}

pub(super) fn wait_for_one(handle: Handle, Flag(is_alertable): Flag, timeout: User<i64>) -> Reply {
    let deadline = deadline(timeout)?;
    let object = resolve(handle)?;
    wait(std::slice::from_ref(&object), false, deadline, is_alertable)
}

pub(super) fn signal_and_wait(
    signaled: Handle,
    awaited: Handle,
    Flag(is_alertable): Flag,
    timeout: User<i64>,
) -> Reply {
    let deadline = deadline(timeout)?;
    let handles = &Process::current().handles;
    let object = resolve(awaited)?;
    match &*handles.get(signaled)? {
        Object::Event(event) => event.set().map(drop)?,
        Object::Semaphore(semaphore) => semaphore.release(1).map(drop)?,
        Object::Mutant(mutant) => mutant.release(current_thread_id()).map(drop)?,
        _ => return Err(NtStatus::OBJECT_TYPE_MISMATCH),
    }
    wait(std::slice::from_ref(&object), false, deadline, is_alertable)
}

pub(super) fn wait_for_several(
    count: u32,
    handles: User<Handle>,
    kind: u32,
    is_alertable: Flag,
    timeout: User<i64>,
) -> Reply {
    wait_for_handles(
        count,
        |count| handles.read_all(count),
        kind,
        is_alertable,
        timeout,
    )
}

pub(super) fn wait_for_several_narrow(
    count: u32,
    handles: User<i32>,
    kind: u32,
    is_alertable: Flag,
    timeout: User<i64>,
) -> Reply {
    let read = |count| {
        let handles = handles.read_all(count)?.into_iter();
        Ok(handles
            .map(|handle| Handle(i64::from(handle) as u64))
            .collect())
    };
    wait_for_handles(count, read, kind, is_alertable, timeout)
}

fn wait_for_handles(
    count: u32,
    read: impl FnOnce(usize) -> Result<Vec<Handle>, NtStatus>,
    kind: u32,
    Flag(is_alertable): Flag,
    timeout: User<i64>,
) -> Reply {
    let count = count as usize;
    if count == 0 || count > WAIT_LIMIT {
        return Err(NtStatus::INVALID_PARAMETER_1);
    }
    let wants_all = match kind {
        WAIT_ALL => true,
        WAIT_ANY => false,
        _ => return Err(NtStatus::INVALID_PARAMETER_3),
    };
    let deadline = deadline(timeout)?;
    let objects = read(count)?
        .into_iter()
        .map(|handle| Process::current().handles.get(handle))
        .collect::<Result<Vec<_>, _>>()?;
    wait(&objects, wants_all, deadline, is_alertable)
}

pub(super) fn create_keyed_event(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
    _flags: u32,
) -> Reply {
    create(handle, access, attributes, |_| {
        Ok(Object::KeyedEvent(KeyedEvent::default()))
    })
}

pub(super) fn open_keyed_event(
    handle: User<Handle>,
    access: u32,
    attributes: User<ObjectAttributes>,
) -> Reply {
    open(handle, access, attributes, |object| {
        matches!(object, Object::KeyedEvent(_))
    })
}

fn meet(handle: Handle, key: u64, side: Side, is_alertable: bool, timeout: User<i64>) -> Reply {
    const IS_NO_KEY: u64 = 1;
    if key & IS_NO_KEY != 0 {
        return Err(NtStatus::INVALID_PARAMETER_1);
    }
    let deadline = deadline(timeout)?;
    let object = Process::current().handles.get(handle)?;
    let keyed = object.expect::<KeyedEvent>()?;
    let Some(event) = keyed.meet(key, side)? else {
        return DONE;
    };
    let waited = wait_for(&[event.waitable()], false, deadline, is_alertable);
    if waited != DONE && !keyed.give_up(key, side, &event) {
        return DONE;
    }
    waited
}

pub(super) fn wait_for_keyed_event(
    handle: Handle,
    key: u64,
    Flag(is_alertable): Flag,
    timeout: User<i64>,
) -> Reply {
    meet(handle, key, Side::Waits, is_alertable, timeout)
}

pub(super) fn release_keyed_event(
    handle: Handle,
    key: u64,
    Flag(is_alertable): Flag,
    timeout: User<i64>,
) -> Reply {
    meet(handle, key, Side::Releases, is_alertable, timeout)
}
